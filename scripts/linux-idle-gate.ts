// What a RUNNING Atlas Desktop costs in the states a user leaves it in, judged against the budgets of
// scripts/linux-idle-bench.ts (GATE_BUDGET): the CI half of #289 (docs/perf/linux-webkit-study.md). Same private display
// as scripts/linux-launch-check.ts (own sway on pixman = llvmpipe, own D-Bus, throwaway HOME; nothing on your screen), with
// the app started as an agent instance (ATLAS_AGENT=1 + its debug socket) so the bench can put it in each state.
//
//   bun scripts/linux-idle-gate.ts [--out DIR] [--env K=V]... [--seconds S] <atlas-desktop binary>
//
//   --out DIR      report.jsonl (one window per scenario, with the per-thread split), app.log, sway.log (default idle-gate-out/)
//   --env K=V      extra environment for the app (repeatable; CI passes WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1)
//   --seconds S    length of each CPU window (default 30)
//   ATLAS_BIN      the atlas CLI the app and the bench use (default target/debug/atlas)
//
// A scenario the bench calls invalid is measured once more (both windows stay in report.jsonl).
// Exit codes: 0 every gated scenario is inside its budget; 1 over budget, invalid twice or a scenario did not run; 2 usage error or a
// missing tool; 3 the private display or the app could not start. Needs: sway, dbus-run-session, python3.
// `wtype` (when present) gives the instance's seat a keyboard so the window has focus, as a user's does; `foot` is the second
// window the unfocused states need (CI installs both).
import { accessSync, closeSync, constants, copyFileSync, mkdirSync, openSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { down, killQuietly, leftovers, prepare, refusal, retryInvalid, session, up } from "./lib/headless";
import { output, which } from "./lib/proc";

const root = resolve(import.meta.dir, "..");
type Options = { out: string; seconds: string; env: string[]; bin: string; atlas: string };

function usage(message: string): never {
  console.error(message);
  process.exit(2);
}
function executable(path: string) {
  try {
    accessSync(path, constants.X_OK);
    return true;
  } catch {
    return false;
  }
}

/**
 * The chat scenarios' engine is `omp` on the PATH: hostd asks the login shell for its environment, so the throwaway
 * HOME's profile carries the folder too. Returns that folder.
 */
function fakeEngine(work: string): string {
  const bin = join(work, "bin");
  mkdirSync(bin, { recursive: true });
  symlinkSync(join(root, "scripts/fixtures/linux-idle/fake-omp.py"), join(bin, "omp"));
  writeFileSync(join(process.env.HOME!, ".profile"), `export PATH="${bin}:$PATH"\n`);
  return bin;
}

/** Runs in the private D-Bus session; returns the script's exit code. */
async function inner(work: string, o: Options): Promise<number> {
  const display = await up(work);
  if (!display) return 3;
  // The contract of an agent instance (crates/atlas-core/src/agent_display.rs): the debug socket sits next to `run/`.
  const sock = join(work, "debug.sock");
  const extra = Object.fromEntries(o.env.map((pair) => [pair.slice(0, pair.indexOf("=")), pair.slice(pair.indexOf("=") + 1)]));
  const env: Record<string, string | undefined> = { ...process.env, ATLAS_AGENT: "1", ATLAS_DEBUG_SOCK: sock, ATLAS_BIN: o.atlas, GDK_BACKEND: "wayland", ...extra };
  delete env.DISPLAY;
  // The bus address exactly as the app expects it: dbus-run-session appends a guid.
  env.DBUS_SESSION_BUS_ADDRESS = `unix:path=${work}/run/bus`;
  env.PATH = `${fakeEngine(work)}:${env.PATH}`;
  const log = openSync(join(work, "app.out"), "w");
  const app = Bun.spawn([o.bin], { env, stdio: ["ignore", log, log], detached: true });
  closeSync(log);
  let keyboard: Bun.Subprocess | undefined;
  const tail = () => console.log(readFileSync(join(work, "app.out"), "utf8").trimEnd().split("\n").slice(-20).join("\n"));
  const info = () => Bun.spawnSync([o.atlas, "desktop", "debug", "info"], { env: process.env, stdout: "ignore", stderr: "ignore" }).exitCode === 0;

  try {
    for (let i = 0; i < 120; i++) {
      if (app.exitCode !== null || app.signalCode !== null) {
        console.log("FAIL: the app ended before its debug bridge answered");
        tail();
        return 3;
      }
      process.env.ATLAS_DEBUG_SOCK = sock;
      if (statSync(sock, { throwIfNoEntry: false })?.isSocket() && info()) break;
      await Bun.sleep(1000);
    }
    process.env.ATLAS_DEBUG_SOCK = sock;
    if (!info()) {
      console.log("FAIL: no debug bridge after 120 s");
      tail();
      return 3;
    }

    // wtype, swaymsg and the bench run without the instance's ATLAS_HOSTD_DIR: the bench finds the instance's processes by
    // it, and must not count itself.
    const outside: Record<string, string | undefined> = { ...process.env };
    delete outside.ATLAS_HOSTD_DIR;

    // A seat with no keyboard never gives a window focus (document.hasFocus() stays false: no caret blink, no focus-only
    // paths). `wtype -k Shift_R` presses and releases one modifier once, then `-s` keeps its virtual keyboard alive: the seat
    // has a keyboard and no key stays held (a held Shift would shift every key the app sees). Only after the display is
    // proven the gate's own, and with the instance's variables spelled out, never inherited by luck.
    if (which("wtype")) {
      const why = refusal(work);
      if (why) {
        console.error(why);
        return 3;
      }
      keyboard = Bun.spawn(["wtype", "-k", "Shift_R", "-s", "7200000"], { env: outside, stdio: ["ignore", "ignore", "ignore"] });
      await Bun.sleep(1000);
      Bun.spawnSync(["swaymsg", '[app_id=".*"] focus'], { env: outside, stdout: "ignore", stderr: "ignore" });
      await Bun.sleep(2000);
      console.log(`page has focus: ${output([o.atlas, "desktop", "debug", "eval", "return document.hasFocus()"])}`);
    }

    const bench = [process.execPath, join(root, "scripts/linux-idle-bench.ts")];
    const report = join(o.out, "report.jsonl");
    const measure = (scenario: string, settle: string) => {
      const p = Bun.spawnSync([...bench, "--sock", sock, "--atlas", o.atlas, "--label", "ci", "--max-load", "0", "--scenario", scenario, "--settle", settle, "--seconds", o.seconds, "--out", report], { env: outside, stderr: "inherit" });
      try {
        const r = JSON.parse(p.stdout.toString());
        console.log(`${r.label}: ${r.totalCpuPct}% of a core over ${r.seconds.toFixed(0)} s ${JSON.stringify(r.cpuPct)}, PSS ${r.pssMb} MB`);
      } catch {
        return 1;
      }
      return p.exitCode ?? 1;
    };
    let code = 0;
    const scenarios = Bun.spawnSync([...bench, "--gate-scenarios"], { env: outside, stderr: "inherit" }).stdout.toString();
    for (const scenario of scenarios.split(/\s+/).filter(Boolean)) {
      // a blurred window rests only after clock.svelte.ts's blurGraceMs (60 s): the unfocused states settle past it
      const settle = scenario.includes("unfocused") ? "70" : "10";
      const result = await retryInvalid(() => measure(scenario, settle));
      if (result === 0) continue;
      console.log(result === 4 ? `FAIL: scenario ${scenario}: INVALID twice (the state did not happen), not a regression` : `FAIL: scenario ${scenario} did not run`);
      code = 1;
    }
    if (Bun.spawnSync([...bench, "--judge", report, "--gate"], { env: process.env, stdio: ["inherit", "inherit", "inherit"] }).exitCode !== 0) code = 1;
    return code;
  } finally {
    keyboard?.kill();
    if (!killQuietly(-app.pid)) app.kill();
    await Bun.sleep(500);
    killQuietly(-app.pid, "SIGKILL");
    // hostd detaches itself from the app: it is found by the instance's own ATLAS_HOSTD_DIR in its environment
    for (const pid of leftovers()) killQuietly(pid);
    await down(display);
    for (const [from, to] of [[join(work, "sway.log"), "sway.log"], [`${process.env.HOME}/.atlas/desktop/app.log`, "app.log"]] as const)
      try {
        copyFileSync(from, join(o.out, to));
      } catch {}
  }
}

const [first, ...rest] = process.argv.slice(2);
if (first === "--inner") process.exit(await inner(rest[0]!, JSON.parse(rest[1]!) as Options));

const args = process.argv.slice(2);
const o: Options = { out: "idle-gate-out", seconds: "30", env: [], bin: "", atlas: "" };
let i = 0;
for (; args.length - i > 1; i += 2) {
  const value = args[i + 1]!;
  if (args[i] === "--out") o.out = value;
  else if (args[i] === "--env") o.env.push(value);
  else if (args[i] === "--seconds") o.seconds = value;
  else usage(`unknown option ${args[i]}`);
}
o.bin = args[i] ?? "";
if (!o.bin) {
  console.error("usage: linux-idle-gate.ts [options] <atlas-desktop binary>");
  process.exit(1);
}
if (!executable(o.bin)) usage(`not executable: ${o.bin}`);
o.bin = realpathSync(o.bin);
o.atlas = resolve(process.env.ATLAS_BIN || join(root, "target/debug/atlas"));
if (!executable(o.atlas)) usage(`no atlas CLI at ${o.atlas} (ATLAS_BIN)`);
mkdirSync(o.out, { recursive: true });
o.out = realpathSync(o.out);
for (const f of ["report.jsonl", "app.log", "sway.log"]) rmSync(join(o.out, f), { force: true });
const work = prepare("1440x900");
process.exit(await session(work, [process.execPath, import.meta.path, "--inner", work, JSON.stringify(o)]));
