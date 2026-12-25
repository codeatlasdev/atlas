// Launch Atlas Desktop on a private headless sway and FAIL when a first user would see a broken app (#283).
//
//   bun scripts/linux-launch-check.ts [options] <atlas-desktop binary | .AppImage>
//
//   --out DIR         where the evidence goes (default launch-check-out/): screenshot.png, app.stderr.txt (the app's
//                     stdout/stderr plus its ~/.atlas/desktop/stderr.log, where GTK/WebKit write),
//                     app.log (the app's own ~/.atlas/desktop/app.log), sway.log, result.txt
//   --size WxH        virtual display size (default 1440x900)
//   --map-timeout S   seconds for the window to map (default 90)
//   --render-timeout S  seconds, after it maps, for the page to paint something (default 60)
//   --settle S        seconds the app must stay up and quiet after the first paint (default 8)
//   --env K=V         extra environment for the app (repeatable)
//   --ignore REGEX    stderr lines matching REGEX are not failures (repeatable)
//
// What fails (each reason is printed as `FAIL <tag>: <detail>` and listed in result.txt):
//   app-exited       the app process ended before the checks finished (a crash, `Aborting`, a missing library)
//   no-window        no window mapped in sway within --map-timeout
//   blank-page       the screenshot is one flat colour (or almost): the page never painted, or painted nothing
//   webprocess-died  no WebKitWebProcess under the app at the end, or the one seen at first paint is gone
//   stderr-marker    the app/WebKit printed a crash, EGL/GBM/Mesa failure, GStreamer `appsrc not found` (a bundle
//                    without its plugins, #265; it shows only once a page plays audio or video, so a clean launch
//                    does not prove playback: scripts/appimage-patch.sh checks the plugins are in the bundle), GLib
//                    CRITICAL, panic, CSP refusal or console error (MARKERS below)
//   app-log-error    the app wrote anything but its startup line to ~/.atlas/desktop/app.log: every line there is
//                    an incident (panic, frontend error from the page's error/unhandledrejection handlers,
//                    host/terminal failure). See crates/atlas-desktop/src/diag.rs
//   coredump         coredumpctl (when present) lists a dump of the app or a WebKit process since the start
//
// Exit codes: 0 every check passed; 1 at least one check failed; 2 usage error or a missing tool (sway, grim,
// dbus-run-session, the binary); 3 the private display could not start.
//
// HOME is a throwaway, or $ATLAS_HEADLESS_HOME when set (scripts/linux-first-run.ts).
// An AppImage runs with APPIMAGE_EXTRACT_AND_RUN=1 (CI and containers have no FUSE). Everything is private: own
// sway, own D-Bus session, throwaway HOME; the user's session is never touched.
//
// Not covered without the debug bridge: console.error calls that are not uncaught errors, and CSP violations
// unless WebKit prints them (they land in MARKERS when it does). When `atlas desktop --agent` works on Linux,
// replace the "markers" and "app log" steps with `atlas desktop debug logs --level error` and `--level csp`;
// the launch/render/crash steps stay as they are.
import { accessSync, closeSync, constants, copyFileSync, mkdirSync, openSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { constants as os } from "node:os";
import { join } from "node:path";
import { down, killQuietly, prepare, session, up, windowPids } from "./lib/headless";
import { output, which } from "./lib/proc";

// stderr lines that mean a broken launch (case-sensitive). Not `libEGL warning: failed to get driver name`
// or `MESA: error: ZINK: vkCreateInstance failed`: Mesa probing a GPU/Vulkan a headless machine does not have before it
// falls back to llvmpipe (seen on GitHub runners, with a page that rendered). A GL that really cannot start shows as
// WebKit's `Could not create ... EGL`, a missing window or a blank page.
export const MARKERS =
  /Aborting|GStreamer element appsrc not found|Process crashed|[Ww]eb ?[Pp]rocess (crashed|terminated|died)|terminated unexpectedly|Segmentation fault|SIGSEGV|SIGABRT|SIGBUS|panicked at|EGL_BAD|EGL_NOT_INITIALIZED|Could not create (an )?(EGL|GL)|Failed to create (an )?(EGL|GBM|GL)|Cannot get default EGL|Error 71 \(Protocol error\)|CRITICAL \*\*|-CRITICAL|Refused to (load|execute|connect|apply|evaluate|frame|create)|Content[- ]Security[- ]Policy|CONSOLE (JS )?ERROR|Uncaught|error while loading shared libraries|cannot open shared object/;

type Options = { out: string; size: string; map: number; render: number; settle: number; env: string[]; ignore: string[]; bin: string };

function parse(args: string[]): Options {
  const o: Options = { out: "launch-check-out", size: "1440x900", map: 90, render: 60, settle: 8, env: [], ignore: [], bin: "" };
  let i = 0;
  for (; args.length - i > 1; i += 2) {
    const value = args[i + 1]!;
    if (args[i] === "--out") o.out = value;
    else if (args[i] === "--size") o.size = value;
    else if (args[i] === "--map-timeout") o.map = Number(value);
    else if (args[i] === "--render-timeout") o.render = Number(value);
    else if (args[i] === "--settle") o.settle = Number(value);
    else if (args[i] === "--env") o.env.push(value);
    else if (args[i] === "--ignore") o.ignore.push(value);
    else {
      console.error(`unknown option ${args[i]}`);
      process.exit(2);
    }
  }
  o.bin = args[i] ?? "";
  return o;
}

/** Pids under `root` (children, grandchildren, ...) with their command name. */
function descendants(root: number): { pid: number; name: string }[] {
  const rows = output(["ps", "-eo", "pid=,ppid=,comm="]).split("\n").map((line) => {
    const [pid, parent, name] = line.trim().split(/\s+/);
    return { pid: Number(pid), parent: Number(parent), name: name ?? "" };
  });
  const under = new Set([root]);
  for (let grew = true; grew; ) {
    grew = false;
    for (const row of rows)
      if (!under.has(row.pid) && under.has(row.parent)) {
        under.add(row.pid);
        grew = true;
      }
  }
  return rows.filter((row) => under.has(row.pid) && row.pid !== root);
}

/** Flat-colour test on a 1/4 scale grab: how many distinct colours, and the commonest one's share per mille. */
function paint(): { colours: number; top: number } {
  const p = Bun.spawnSync(["grim", "-s", "0.25", "-t", "ppm", "-"], { env: process.env, stderr: "ignore" });
  const image = p.stdout;
  let offset = 0;
  for (let line = 0; line < 3; line++) offset = image.indexOf(10, offset) + 1;
  const seen = new Map<number, number>();
  let pixels = 0;
  let top = 0;
  for (let i = offset; offset > 0 && i + 2 < image.length; i += 3, pixels++) {
    const colour = (image[i]! << 16) | (image[i + 1]! << 8) | image[i + 2]!;
    const count = (seen.get(colour) ?? 0) + 1;
    seen.set(colour, count);
    if (count > top) top = count;
  }
  return pixels ? { colours: seen.size, top: Math.trunc((top * 1000) / pixels) } : { colours: 0, top: 1000 };
}

function describe(p: { colours: number; top: number }) {
  return `colours=${p.colours} top=${p.top}permille`;
}
const isPainted = (p: { colours: number; top: number }) => p.colours >= 12 && p.top <= 985;

/** What the app printed and logged, and any dump of it since `start`. */
function judgeOutput(work: string, o: Options, start: number, fail: (tag: string, detail: string) => void) {
  // 4. what the app printed (stderr) and wrote to its own log
  // The app points its own stderr at ~/.atlas/desktop/stderr.log when nobody watches it (#347: a redirect to a file counts), so
  // GTK, WebKit and the web processes write there, not to app.out. Read both, or the markers see nothing (#426).
  const read = (path: string) => {
    try {
      return readFileSync(path, "utf8");
    } catch {
      return "";
    }
  };
  const lines = (text: string) => text.split("\n").filter((line, i, all) => line || i < all.length - 1);
  const stderr = read(join(work, "app.out")) + read(`${process.env.HOME}/.atlas/desktop/stderr.log`);
  writeFileSync(join(o.out, "app.stderr.txt"), stderr);
  copyFileSync(join(work, "sway.log"), join(o.out, "sway.log"));
  const appLog = read(`${process.env.HOME}/.atlas/desktop/app.log`);
  writeFileSync(join(o.out, "app.log"), appLog);
  const summary = (found: string[]) => found.slice(0, 5).map((line) => line.slice(0, 240)).join("|");
  const ignored = o.ignore.map((pattern) => new RegExp(pattern));
  const hits = lines(stderr).filter((line) => MARKERS.test(line) && !ignored.some((re) => re.test(line)));
  if (hits.length) fail("stderr-marker", summary(hits));
  // The startup line (`linux graphics: …`) is information; every other line is an incident.
  const bad = lines(appLog).filter((line) => !/^[0-9]+ linux graphics: /.test(line));
  if (bad.length) fail("app-log-error", summary(bad));

  // 5. a dump of the app or WebKit since the start, when the machine keeps them
  if (which("coredumpctl")) {
    const dumps = output(["coredumpctl", "list", "--no-pager", "--no-legend", "--since", `@${start}`]).split("\n").filter((l) => /atlas|WebKit/.test(l));
    if (dumps.length) fail("coredump", dumps.slice(0, 3).join("|"));
  }
}

/** Runs in the private D-Bus session; returns the script's exit code. */
async function inner(work: string, o: Options): Promise<number> {
  const display = await up(work);
  if (!display) return 3;
  process.env.APPIMAGE_EXTRACT_AND_RUN ||= "1";

  const fails: string[] = [];
  const fail = (tag: string, detail: string) => {
    fails.push(`${tag}: ${detail}`);
    console.log(`FAIL ${tag}: ${detail}`);
  };

  const start = Math.floor(Date.now() / 1000);
  const log = openSync(join(work, "app.out"), "w");
  const extra = Object.fromEntries(o.env.map((pair) => [pair.slice(0, pair.indexOf("=")), pair.slice(pair.indexOf("=") + 1)]));
  // `detached` puts the app in a session of its own, so its whole group can be stopped at the end.
  const app = Bun.spawn([o.bin], { env: { ...process.env, ...extra }, stdio: ["ignore", log, log], detached: true });
  closeSync(log);
  const alive = () => app.exitCode === null && app.signalCode === null;
  const ended = () => (app.signalCode ? 128 + os.signals[app.signalCode as NodeJS.Signals] : app.exitCode);
  const webprocess = () => descendants(app.pid).filter((p) => p.name.startsWith("WebKitWebProces")).map((p) => p.pid).sort((a, b) => a - b).join(" ");
  // True once sway shows a window owned by the app or by something it started (an AppImage's AppRun, a wrapper script).
  const windowMapped = () => {
    const windows = windowPids();
    return windows.includes(app.pid) || (windows.length > 0 && descendants(app.pid).some((p) => windows.includes(p.pid)));
  };

  // 1. the window maps
  let mapped = false;
  for (let i = 0; i < o.map * 10 && !mapped; i++) {
    mapped = windowMapped();
    if (mapped || !alive()) break;
    await Bun.sleep(100);
  }
  await Bun.sleep(100); // lets an exit that already happened be seen
  if (!alive()) fail("app-exited", `the app ended with status ${ended()} before its window mapped`);
  else if (!mapped) fail("no-window", `no window of pid ${app.pid} mapped in ${o.map}s`);

  // 2. the page paints something
  let first = "";
  if (fails.length === 0) {
    let painted = false;
    for (let i = 0; i < o.render && alive() && !painted; i++) {
      painted = isPainted(paint());
      if (!painted) await Bun.sleep(1000);
    }
    if (!alive()) fail("app-exited", `the app ended with status ${ended()} while the page was loading`);
    else if (!painted) fail("blank-page", `nothing but a flat colour after ${o.render}s (${describe(paint())})`);
    first = webprocess();
  }

  // 3. it stays up and quiet
  if (fails.length === 0) {
    for (let i = 0; i < o.settle && alive(); i++) await Bun.sleep(1000);
    if (alive()) {
      const seen = paint();
      if (!isPainted(seen)) fail("blank-page", `the page went flat after painting (${describe(seen)})`);
      const now = webprocess();
      if (!first) fail("webprocess-died", "no WebKitWebProcess under the app although the page painted");
      else if (now !== first) fail("webprocess-died", `WebKitWebProcess was [${first}] at first paint and is [${now}] now`);
    } else fail("app-exited", `the app ended with status ${ended()} after painting`);
  }

  Bun.spawnSync(["grim", join(o.out, "screenshot.png")], { env: process.env, stderr: "ignore" });
  if (!killQuietly(-app.pid)) app.kill();
  await Bun.sleep(500);
  killQuietly(-app.pid, "SIGKILL");
  await down(display);

  judgeOutput(work, o, start, fail);

  const result = fails.length === 0 ? "result: pass\n" : `result: fail\n${fails.map((f) => `FAIL ${f}\n`).join("")}`;
  writeFileSync(join(o.out, "result.txt"), `binary: ${o.bin}\nseconds: ${Math.floor(Date.now() / 1000) - start}\n${result}`);
  if (fails.length === 0) console.log(`PASS: window mapped, page painted, no crash, no error (${o.out})`);
  return fails.length === 0 ? 0 : 1;
}

if (import.meta.main) {
  const [first, ...rest] = process.argv.slice(2);
  if (first === "--inner") {
    const [work, options] = rest;
    process.exit(await inner(work!, JSON.parse(options!) as Options));
  }
  const o = parse(process.argv.slice(2));
  if (!o.bin) {
    console.error("usage: linux-launch-check.ts [options] <binary|AppImage>");
    process.exit(1);
  }
  try {
    accessSync(o.bin, constants.X_OK);
  } catch {
    console.error(`not executable: ${o.bin}`);
    process.exit(2);
  }
  o.bin = realpathSync(o.bin);
  mkdirSync(o.out, { recursive: true });
  o.out = realpathSync(o.out);
  for (const f of ["screenshot.png", "app.stderr.txt", "app.log", "sway.log", "result.txt"]) rmSync(join(o.out, f), { force: true });
  const work = prepare(o.size);
  process.exit(await session(work, [process.execPath, import.meta.path, "--inner", work, JSON.stringify(o)]));
}
