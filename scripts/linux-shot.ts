// Run Atlas Desktop on a private, invisible Wayland display and screenshot it: the Linux stand-in for the
// macOS agent instances (#280). Nothing appears on your screen, nothing touches your HOME, hostd or D-Bus.
//
//   bun scripts/linux-shot.ts [--bin PATH] [--size WxH] [--wait SECS] [--env K=V]... [--times N] OUT.png
//
// Headless sway (scripts/lib/headless.ts) with its own XDG_RUNTIME_DIR, a private `dbus-run-session`, a throwaway
// HOME/ATLAS_HOSTD_DIR. The app gets a Wayland socket and XWayland, like a real session. `--times N` writes
// OUT-1.png … OUT-N.png, one every 250 ms from the moment the window maps: a film of the first frames, to catch a
// flash of the wrong theme or a layout shift. To pass or fail a launch (crashes, blank page, errors) use
// scripts/linux-launch-check.ts.
// Needs: sway, grim, dbus-run-session (Arch: `pacman -S sway grim`, Debian/Ubuntu: `apt install sway grim`).
import { accessSync, closeSync, constants, copyFileSync, openSync, realpathSync } from "node:fs";
import { join, resolve } from "node:path";
import { down, killQuietly, mapped, prepare, session, up } from "./lib/headless";

type Options = { bin: string; size: string; wait: number; times: number; env: string[]; out: string };

async function inner(work: string, o: Options): Promise<number> {
  const display = await up(work);
  if (!display) return 3;
  const extra = Object.fromEntries(o.env.map((pair) => [pair.slice(0, pair.indexOf("=")), pair.slice(pair.indexOf("=") + 1)]));
  const log = openSync(join(work, "app.out"), "w");
  const app = Bun.spawn([o.bin], { env: { ...process.env, ...extra }, stdio: ["ignore", log, log], detached: true });
  closeSync(log);
  // The moment the window maps, then the frames.
  for (let i = 0; i < 200 && !mapped(app.pid); i++) await Bun.sleep(50);
  const grim = (file: string) => Bun.spawnSync(["grim", file], { env: process.env, stderr: "inherit" }).exitCode ?? 1;
  const stem = o.out.replace(/\.png$/, "");
  let code = 0;
  if (o.times > 1)
    for (let i = 1; i <= o.times && code === 0; i++) {
      code = grim(`${stem}-${i}.png`);
      await Bun.sleep(250);
    }
  else {
    await Bun.sleep(o.wait * 1000);
    code = grim(o.out);
  }
  if (!killQuietly(-app.pid)) app.kill();
  await Bun.sleep(500);
  await down(display);
  // What the app printed and logged, next to the picture.
  for (const [from, to] of [[join(work, "app.out"), `${stem}.stderr.txt`], [join(work, "home/.atlas/desktop/app.log"), `${stem}.app.log`]] as const)
    try {
      copyFileSync(from, to);
    } catch {}
  if (code === 0) console.log(o.out);
  return code;
}

const [first, ...rest] = process.argv.slice(2);
if (first === "--inner") process.exit(await inner(rest[0]!, JSON.parse(rest[1]!) as Options));

const args = process.argv.slice(2);
const o: Options = { bin: "target/debug/atlas-desktop", size: "1440x900", wait: 12, times: 1, env: [], out: "" };
let i = 0;
for (; args.length - i > 1; i += 2) {
  const value = args[i + 1]!;
  if (args[i] === "--bin") o.bin = value;
  else if (args[i] === "--size") o.size = value;
  else if (args[i] === "--wait") o.wait = Number(value);
  else if (args[i] === "--env") o.env.push(value);
  else if (args[i] === "--times") o.times = Number(value);
  else {
    console.error(`unknown option ${args[i]}`);
    process.exit(2);
  }
}
if (!args[i]) {
  console.error("usage: linux-shot.ts [options] OUT.png");
  process.exit(1);
}
o.out = resolve(args[i]!);
try {
  accessSync(o.bin, constants.X_OK);
} catch {
  console.error(`not executable: ${o.bin}`);
  process.exit(2);
}
o.bin = realpathSync(o.bin);
const work = prepare(o.size);
process.exit(await session(work, [process.execPath, import.meta.path, "--inner", work, JSON.stringify(o)]));
