// A first Linux user, with the builds you have in hand instead of whatever install.sh would download: a throwaway
// HOME, the CLI installed the way `install.sh` installs it (`atlas install`), `atlas doctor`, then Atlas Desktop
// installed by `atlas desktop --from <your build>` and OPENED on a private headless sway
// (scripts/linux-launch-check.ts: it fails on a crash, a blank page or an error in the app's log).
//
//   bun scripts/linux-first-run.ts --cli target/debug/atlas --desktop target/debug/atlas-desktop [--out DIR] [--skel DIR] [launch-check options]
//
// --desktop is an atlas-desktop binary or an .AppImage. --skel is the new account's skeleton (default this machine's
// /etc/skel: Arch's has .bash_profile, which a non-login terminal never reads; Ubuntu's has .profile and .bashrc). No sudo,
// nothing outside the throwaway HOME (the shell's own config dirs are unset so fish/nushell files never land in yours), no
// network: install.sh's download is the only step not exercised, because it is the only one that fetches a published build.
// Exit codes: 0 pass; 1 a step failed (the last line says which); 2 usage; 3 as linux-launch-check.ts.
import { accessSync, constants, cpSync, existsSync, mkdirSync, mkdtempSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const args = process.argv.slice(2);
const o = { cli: "", desktop: "", out: "first-run-out", skel: "/etc/skel" };
let i = 0;
for (; i < args.length; i += 2) {
  const key = args[i]!.slice(2);
  if (!args[i]!.startsWith("--") || !(key in o)) break;
  o[key as keyof typeof o] = args[i + 1] ?? "";
}
const executable = (path: string) => {
  try {
    accessSync(path, constants.X_OK);
    return true;
  } catch {
    return false;
  }
};
if (!executable(o.cli) || !executable(o.desktop)) {
  console.error("usage: linux-first-run.ts --cli ATLAS --desktop ATLAS_DESKTOP|APPIMAGE [--out DIR] [--skel DIR] [launch-check options]");
  process.exit(2);
}
const cli = realpathSync(o.cli);
const desktop = realpathSync(o.desktop);
mkdirSync(o.out, { recursive: true });
const out = realpathSync(o.out);

const home = mkdtempSync(join(process.env.TMPDIR || tmpdir(), "atlas-first-run."));
process.on("exit", () => rmSync(home, { recursive: true, force: true }));
// A new account starts from the distro's skeleton (.bashrc, .bash_profile): `atlas install` adds its PATH line to the
// startup files that exist, so an empty HOME is not what a first user has.
if (existsSync(o.skel)) for (const entry of readdirSync(o.skel)) cpSync(join(o.skel, entry), join(home, entry), { recursive: true, verbatimSymlinks: true });
if (![".bashrc", ".bash_profile", ".profile"].some((f) => existsSync(join(home, f)))) writeFileSync(join(home, ".bashrc"), "");

/** Runs a command as a first user's shell would: nothing of the caller's, nothing of Atlas. */
function user(cmd: string[]) {
  const env: Record<string, string | undefined> = { ...process.env, HOME: home, SHELL: "/bin/bash", PATH: "/usr/local/bin:/usr/bin:/bin" };
  for (const name of ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "ZDOTDIR", "ATLAS_BIN", "ATLAS_HOSTD_DIR"]) delete env[name];
  const p = Bun.spawnSync(cmd, { env });
  return { ok: p.exitCode === 0, out: p.stdout.toString(), err: p.stderr.toString() };
}
const step = (message: string) => console.log(`▶ ${message}`);
function die(message: string, ...shown: string[]): never {
  process.stderr.write(shown.join(""));
  console.error(`FAIL first-run: ${message}`);
  process.exit(1);
}
const atlas = join(home, ".atlas/bin/atlas");

step("atlas install (what install.sh runs after the download)");
let r = user([cli, "install"]);
writeFileSync(join(out, "install.txt"), r.out + r.err);
if (!r.ok) die("atlas install failed", r.out, r.err);
if (!executable(atlas)) die("atlas install left no ~/.atlas/bin/atlas");

step("atlas --version, atlas doctor --json");
r = user([atlas, "--version"]);
process.stdout.write(r.out);
writeFileSync(join(out, "version.txt"), r.out);
if (!r.ok) die("atlas --version failed", r.err);
r = user([atlas, "doctor", "--json"]);
writeFileSync(join(out, "doctor.json"), r.out);
writeFileSync(join(out, "doctor.err"), r.err);
if (!r.ok) die("atlas doctor reports a failing check", r.out, r.err);

step(`atlas desktop --from ${desktop} (installs, does not open)`);
r = user([atlas, "desktop", "--from", desktop, "--no-open"]);
writeFileSync(join(out, "desktop-install.txt"), r.out + r.err);
if (!r.ok) die("atlas desktop --from failed", r.out, r.err);
const app = join(home, ".local/bin/atlas-desktop");
if (!executable(app)) die(`atlas desktop --from left no ${app}`);

step("open the installed app");
const check = Bun.spawnSync([process.execPath, join(import.meta.dir, "linux-launch-check.ts"), "--out", out, ...args.slice(i), app], {
  env: { ...process.env, ATLAS_HEADLESS_HOME: home },
  stdio: ["inherit", "inherit", "inherit"],
});
process.exit(check.exitCode);
