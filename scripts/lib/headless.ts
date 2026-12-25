// A private, invisible Wayland display for a desktop app (linux-launch-check, linux-idle-gate, linux-shot,
// linux-startup-bench). Never the caller's session (Hyprland, GNOME, ...): own XDG_RUNTIME_DIR, own sway on wlroots'
// `headless` backend with the pixman renderer (no GPU needed), a throwaway HOME. Nothing appears on any screen.
//
//   prepare(WxH)        outside: makes the work dir (run/, home/, sway.conf, session.conf), removed when the script exits
//   session(work, cmd)  runs cmd in a private D-Bus session with NOTHING activatable (see below)
//   up(work)            inside that session: starts sway, points this process's HOME, XDG_*, SWAYSOCK, WAYLAND_DISPLAY at it
//   mapped(pid)         true once sway's tree has a window of that pid
//   down(display)       stops sway and what the session left running
import { chmodSync, existsSync, mkdirSync, mkdtempSync, openSync, closeSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { constants as os, tmpdir } from "node:os";
import { join } from "node:path";
import { output, which } from "./proc";

export type Env = Record<string, string | undefined>;

export function prepare(size: string): string {
  for (const tool of ["sway", "grim", "dbus-run-session"])
    if (!which(tool)) {
      console.error(`missing: ${tool}`);
      process.exit(2);
    }
  const work = mkdtempSync(join(process.env.TMPDIR || tmpdir(), "atlas-headless."));
  process.on("exit", () => rmSync(work, { recursive: true, force: true }));
  mkdirSync(join(work, "run"));
  mkdirSync(join(work, "home"));
  chmodSync(join(work, "run"), 0o700);
  writeFileSync(
    join(work, "session.conf"),
    `<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=${work}/run/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
`,
  );
  writeFileSync(join(work, "sway.conf"), `output HEADLESS-1 resolution ${size}\ndefault_border none\nexec_always true\n`);
  return work;
}

const CALLERS_DISPLAY = ["WAYLAND_DISPLAY", "DISPLAY", "SWAYSOCK", "HYPRLAND_INSTANCE_SIGNATURE", "GDK_BACKEND"];

/** The private bus has no <servicedir>: a client of it can never auto-activate Nautilus, xdg-desktop-portal(-gtk/-hyprland)
 * or any other service, which (started with the caller's WAYLAND_DISPLAY) would open windows on the user's screen
 * (incident 2026-11-14). Never plain `dbus-run-session` with the distro's session.conf. dbus-run-session ends the
 * daemon with its program; the daemon starts without the caller's display variables. Returns the program's exit code. */
export async function session(work: string, cmd: string[]): Promise<number> {
  const env: Env = { ...process.env };
  for (const name of [...CALLERS_DISPLAY, "DBUS_SESSION_BUS_ADDRESS"]) delete env[name];
  env.HOME = process.env.ATLAS_HEADLESS_HOME || join(work, "home");
  env.XDG_RUNTIME_DIR = join(work, "run");
  env.ATLAS_ALLOW_HOME = "1";
  const child = Bun.spawn(["dbus-run-session", `--config-file=${work}/session.conf`, "--", ...cmd], { env, stdio: ["inherit", "inherit", "inherit"] });
  const pass = (signal: NodeJS.Signals) => child.kill(signal);
  process.on("SIGINT", pass).on("SIGTERM", pass).on("SIGHUP", pass);
  await child.exited;
  return child.signalCode ? 128 + os.signals[child.signalCode as NodeJS.Signals] : (child.exitCode ?? 1);
}

export type Display = { sway: Bun.Subprocess };

async function waitFor<T>(found: () => T | undefined): Promise<T | undefined> {
  for (let i = 0; i < 100; i++) {
    const value = found();
    if (value) return value;
    await Bun.sleep(50);
  }
  return found();
}

/** Starts sway and points this process's environment at it; null (with sway's log) when it did not start. */
export async function up(work: string): Promise<Display | null> {
  const env = process.env;
  for (const name of [...CALLERS_DISPLAY, "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"]) delete env[name];
  // HOME is a fresh throwaway unless the caller brings one (ATLAS_HEADLESS_HOME: linux-first-run installs into it first).
  env.HOME = env.ATLAS_HEADLESS_HOME || join(work, "home");
  env.XDG_RUNTIME_DIR = join(work, "run");
  env.ATLAS_HOSTD_DIR = `${env.HOME}/.atlas`;
  // A build from the checkout refuses a HOME it was not given: this one is the throwaway above.
  env.ATLAS_ALLOW_HOME = "1";
  // The app reads the desktop it runs on (tiling, title row): ours is sway, not the caller's.
  // NO_AT_BRIDGE/GTK_A11Y: no at-spi launcher, which would bind an accessibility bus (an orphan once rebound the user's).
  Object.assign(env, { NO_AT_BRIDGE: "1", GTK_A11Y: "none", XDG_CURRENT_DESKTOP: "sway", XDG_SESSION_TYPE: "wayland" });
  Object.assign(env, { WLR_BACKENDS: "headless", WLR_LIBINPUT_NO_DEVICES: "1", WLR_RENDERER: "pixman" });
  const log = openSync(join(work, "sway.log"), "w");
  const sway = Bun.spawn(["sway", "-c", join(work, "sway.conf")], { env, stdio: ["ignore", log, log] });
  closeSync(log);
  const run = env.XDG_RUNTIME_DIR;
  const entry = (pattern: RegExp) => readdirSync(run).sort().find((name) => pattern.test(name));
  const ipc = await waitFor(() => entry(/^sway-ipc\..*\.sock$/));
  const wayland = entry(/^wayland-[0-9]*$/);
  if (!ipc || !wayland) {
    process.stderr.write(`the private sway did not start:\n${readFileSync(join(work, "sway.log"), "utf8")}`);
    sway.kill();
    return null;
  }
  env.SWAYSOCK = join(run, ipc);
  env.WAYLAND_DISPLAY = wayland;
  // The X display of sway's own XWayland, as a real session exports it: the AppImage's AppRun forces GDK_BACKEND=x11.
  // sway sets DISPLAY in its own environment when it starts XWayland (lazily), so a process sway starts shows it.
  const display = join(work, "display");
  rmSync(display, { force: true });
  Bun.spawnSync(["swaymsg", "exec", `sh -c 'printf %s "$DISPLAY" > ${display}'`], { env, stdout: "ignore", stderr: "ignore" });
  const x = await waitFor(() => (existsSync(display) ? readFileSync(display, "utf8") : ""));
  if (x) env.DISPLAY = x;
  return { sway };
}

/** Pids of every process whose environment names this session's hostd directory (hostd detaches itself and would outlive
 * the app). Nothing of anyone else's can match. Linux only: reads /proc. */
export function leftovers(): number[] {
  const entry = `ATLAS_HOSTD_DIR=${process.env.ATLAS_HOSTD_DIR}`;
  if (!existsSync("/proc")) return [];
  return readdirSync("/proc")
    .filter((name) => /^[0-9]+$/.test(name) && Number(name) !== process.pid)
    .filter((name) => {
      try {
        return readFileSync(`/proc/${name}/environ`, "utf8").split("\0").includes(entry);
      } catch {
        return false;
      }
    })
    .map(Number);
}

export function killQuietly(pid: number, signal: NodeJS.Signals = "SIGTERM"): boolean {
  try {
    process.kill(pid, signal);
    return true;
  } catch {
    return false;
  }
}

export async function down({ sway }: Display) {
  sway.kill();
  await sway.exited;
  for (const pid of leftovers()) killQuietly(pid);
}

/** Why input must not be sent to the display, or null. Before any input (wtype, swaymsg focus): the runtime dir, the Wayland
 * socket and sway's socket are all inside this session's own work dir, never the caller's (/run/user/...). */
export function refusal(work: string, env: Env = process.env): string | null {
  const run = env.XDG_RUNTIME_DIR ?? "";
  const wayland = env.WAYLAND_DISPLAY ?? "";
  const sway = env.SWAYSOCK ?? "";
  if (run !== `${work}/run`) return `REFUSED: XDG_RUNTIME_DIR=${run} is not this session's ${work}/run`;
  if (run.startsWith("/run/user/")) return `REFUSED: XDG_RUNTIME_DIR=${run} is a user session`;
  if (!wayland || wayland.includes("/") || wayland.includes("..")) return `REFUSED: WAYLAND_DISPLAY=${wayland} is not a socket name inside ${run}`;
  if (!statSync(`${run}/${wayland}`, { throwIfNoEntry: false })?.isSocket())
    return `REFUSED: WAYLAND_DISPLAY=${wayland} is not a socket inside ${run}`;
  if (!sway.startsWith(`${run}/`)) return `REFUSED: SWAYSOCK=${sway} is outside ${run}`;
  return null;
}

/** The pids of the windows sway shows. */
export const windowPids = (): number[] => [...output(["swaymsg", "-t", "get_tree"]).matchAll(/"pid": ([0-9]+)/g)].map((m) => Number(m[1]));

export const mapped = (pid: number): boolean => windowPids().includes(pid);

/** A bench that exits 4 says its own measurement is not valid (the state it measures did not happen): measure once more.
 * The second exit code is the answer, so two invalid runs stay "invalid" (4) and are never reported as a regression. */
export async function retryInvalid(measure: () => number | Promise<number>): Promise<number> {
  const code = await measure();
  if (code !== 4) return code;
  console.error("invalid run: one more try");
  return measure();
}
