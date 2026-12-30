// bun scripts/heavy.ts <cmd...>: run a heavy job (cargo build, the gate, a bench) as the only one of its kind here.
// With an atlas that has the machine-wide queue (`atlas run --heavy`, probed with `atlas heavy status`, the old words, which every released atlas knows), the job goes through
// it: at most N heavy jobs at once across every worktree and agent (default min(cores/2, GB of memory/8); ATLAS_HEAVY_SLOTS or heavy.slots
// in ~/.atlas/config.json), first come first served, under `nice`, after the load
// and memory pressure drop (ATLAS_HEAVY_MAXLOAD, ATLAS_HEAVY_MINMEM, ATLAS_HEAVY_WAIT), with CARGO_BUILD_JOBS capped.
// `atlas machine queue status` shows who runs and who waits (crates/atlas-core/src/heavy.rs).
// An installed atlas that predates the queue, or none at all, gets the per-user fallback below: one job at a
// time per user (a lock), started when the 5-minute load is under ATLAS_HEAVY_MAXLOAD (default: 0.75 * the number of
// CPUs) and, on macOS and Linux, at least ATLAS_HEAVY_MINMEM percent of memory is free (default 20), under `nice`. Several
// worktrees or agents building at once froze the machine and made timing tests flaky (2026-10-15, PR #106; again 2026-11-13).
// The label is the command itself (`bun run check`, not `bun`): the queue's run history is keyed by it, and
// `atlas_estimate` reads that history to tell one action's duration from another's. ATLAS_HEAVY_LABEL overrides it.
import { accessSync, constants, existsSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { availableParallelism, constants as os, homedir, tmpdir } from "node:os";
import { basename, join } from "node:path";
import { output, which } from "./lib/proc";

const env = process.env;

/** Runs the command on this terminal; the signals that stop us are passed on, and its end is ours. */
async function forward(cmd: string[], extra: Record<string, string> = {}): Promise<number> {
  const bin = which(cmd[0]!) ?? cmd[0]!;
  let child: Bun.Subprocess;
  try {
    child = Bun.spawn([bin, ...cmd.slice(1)], { env: { ...env, ...extra }, stdio: ["inherit", "inherit", "inherit"] });
  } catch (e) {
    console.error(`heavy: cannot run ${cmd[0]}: ${e instanceof Error ? e.message : String(e)}`);
    return 127;
  }
  const pass = (signal: NodeJS.Signals) => child.kill(signal);
  process.on("SIGINT", pass).on("SIGTERM", pass).on("SIGHUP", pass);
  await child.exited;
  process.off("SIGINT", pass).off("SIGTERM", pass).off("SIGHUP", pass);
  return child.signalCode ? 128 + os.signals[child.signalCode as NodeJS.Signals] : (child.exitCode ?? 1);
}

/** The first atlas that has the queue: ATLAS_BIN, the one on PATH, the installed one. */
function queueAtlas(): string | undefined {
  const installed = join(env.HOME || homedir(), ".atlas/bin", process.platform === "win32" ? "atlas.exe" : "atlas");
  return [env.ATLAS_BIN, which("atlas"), installed].find((atlas): atlas is string => {
    if (!atlas) return false;
    try {
      accessSync(atlas, constants.X_OK);
      return Bun.spawnSync([atlas, "heavy", "status", "--json"], { stdout: "ignore", stderr: "ignore" }).exitCode === 0;
    } catch {
      return false;
    }
  });
}

/** The pid file is created with O_CREAT|O_EXCL, so of two jobs exactly one wins on every OS. A lock whose pid is gone is
 * stale. So is one that stays empty across two looks: its writer created the file but could not write its pid (a full
 * /tmp, 2026-11-16), which left nothing to check, so every later job waited forever. */
let emptySeen = 0;
function take(lock: string): boolean {
  const create = () => {
    try {
      writeFileSync(lock, `${process.pid}\n`, { flag: "wx" });
      return statSync(lock).size > 0;
    } catch {
      return false;
    }
  };
  if (create()) return true;
  const owner = holder(lock);
  if (owner) {
    emptySeen = 0;
    // Another job may have replaced a dead owner's lock meanwhile: it must still name that pid.
    if (!alive(Number(owner)) && holder(lock) === owner) rmSync(lock, { force: true });
  } else if (existsSync(lock) && ++emptySeen >= 2) {
    emptySeen = 0;
    rmSync(lock, { force: true });
    return create();
  }
  return false;
}

function holder(lock: string): string {
  try {
    return readFileSync(lock, "utf8").trim();
  } catch {
    return "";
  }
}

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

/** Percent of memory free: Linux MemAvailable/MemTotal, macOS kern.memorystatus_level; undefined when unknown (gate open).
 * ATLAS_HEAVY_MEMFREE injects a reading (tests). */
function memoryFree(): number | undefined {
  if (env.ATLAS_HEAVY_MEMFREE) return Number(env.ATLAS_HEAVY_MEMFREE);
  if (existsSync("/proc/meminfo")) {
    const text = readFileSync("/proc/meminfo", "utf8");
    const kb = (key: string) => Number(new RegExp(`^${key}:\\s*(\\d+)`, "m").exec(text)?.[1]);
    const free = Math.trunc((kb("MemAvailable") * 100) / kb("MemTotal"));
    return Number.isFinite(free) ? free : undefined;
  }
  const level = output(["sysctl", "-n", "kern.memorystatus_level"]);
  return level ? Number(level) : undefined;
}

async function fallback(cmd: string[]): Promise<number> {
  const lock = env.ATLAS_HEAVY_LOCK || join(env.TMPDIR || tmpdir(), `atlas-heavy-${process.getuid?.() ?? 0}.lock`);
  const cores = availableParallelism();
  const max = Number(env.ATLAS_HEAVY_MAXLOAD || Math.max(1, Math.floor((cores * 3) / 4)));
  const minFree = Number(env.ATLAS_HEAVY_MINMEM || 20); // percent; 0 turns the gate off
  const patience = Number(env.ATLAS_HEAVY_WAIT || 600); // seconds to wait for load and memory; then run anyway, warned

  let waiting = "";
  while (!take(lock)) {
    if (!waiting) console.error(`heavy: waiting for ${holder(lock)} to finish (${cmd.join(" ")})`);
    waiting = "lock";
    await Bun.sleep(2000);
  }
  const release = () => rmSync(lock, { force: true });
  process.on("exit", release);
  // Before the job starts a signal ends us; `exit` releases the lock.
  const stop = (signal: NodeJS.Signals) => process.exit(128 + os.signals[signal]);
  process.on("SIGINT", stop).on("SIGTERM", stop).on("SIGHUP", stop);
  const started = Date.now();
  for (;;) {
    // Memory first: it freezes a machine, a busy CPU only slows it. An unreadable figure (no `uptime` on Windows)
    // leaves its gate open.
    const load = /load averages*: *[\d.]+,? +([\d.]+)/.exec(output(["uptime"]))?.[1];
    const free = memoryFree();
    let why = "";
    if (minFree > 0 && free !== undefined && free < minFree) why = `only ${free}% of memory free (< ${minFree}%)`;
    else if (load !== undefined && Math.trunc(Number(load)) >= max) why = `load ${Math.trunc(Number(load))} >= ${max}`;
    if (!why) break;
    if ((Date.now() - started) / 1000 >= patience) {
      console.error(`heavy: ${why} after ${patience}s; running anyway, timing-sensitive tests may flake`);
      break;
    }
    if (waiting !== why) console.error(`heavy: ${why}, waiting up to ${patience}s`);
    waiting = why;
    await Bun.sleep(5000);
  }
  process.off("SIGINT", stop).off("SIGTERM", stop).off("SIGHUP", stop);
  // One job at a time here, so it may use every core; a cap the user set stays theirs.
  const nice = which("nice") ? ["nice", "-n", "10"] : [];
  return forward([...nice, ...cmd], { CARGO_BUILD_JOBS: env.CARGO_BUILD_JOBS || String(cores) });
}

const cmd = process.argv.slice(2);
if (cmd.length === 0) {
  console.error("usage: bun scripts/heavy.ts <cmd...>");
  process.exit(2);
}
const atlas = queueAtlas();
if (atlas) {
  const label = env.ATLAS_HEAVY_LABEL || [basename(cmd[0]!), ...cmd.slice(1)].join(" ").slice(0, 60).trimEnd();
  process.exit(await forward([atlas, "run", "--heavy", "--label", label, "--", ...cmd]));
}
process.exit(await fallback(cmd));
