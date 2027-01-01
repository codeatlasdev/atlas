// bun run desktop:dev [--real-home] [--fresh] [--dry-run] [--json]
// The one command that opens Atlas Dev on your screen with hot reload, the same for a person, `atlas dev desktop`,
// `atlas app --dev` and an agent asked to open it. Vite reloads the page; a Rust change rebuilds and reopens the app.
//   (default)    its own state in ~/.atlas-dev, started from your projects and settings, so the installed Atlas can stay
//                open and nothing it owns is written. Everything else in your home (sign-ins, tools) is the real one.
//   --real-home  use your real ~/.atlas (close the installed Atlas first). Always so on Windows, which ignores HOME.
//   --fresh      forget the dev state first, to see the first run
//   --dry-run    say what would run, change nothing; --json for a program
import { connect } from "node:net";
import { copyFileSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, rmSync, symlinkSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";
import { must, which } from "./lib/proc";

const FLAGS = ["--real-home", "--fresh", "--dry-run", "--json"];
const args = process.argv.slice(2);
const unknown = args.find((a) => !FLAGS.includes(a));
if (unknown) {
  console.error(`unknown option ${unknown}\nusage: bun run desktop:dev ${FLAGS.map((f) => `[${f}]`).join(" ")}`);
  process.exit(2);
}
const has = (flag: string) => args.includes(flag);

const root = resolve(import.meta.dir, "..");
const shell = join(root, "crates/atlas-desktop");
const real = homedir();
const own = !has("--real-home") && process.platform !== "win32";
const home = own ? join(real, ".atlas-dev") : real;
const url = new URL(JSON.parse(readFileSync(join(shell, "tauri.conf.json"), "utf8")).build.devUrl);
// Where `atlas desktop debug` looks without being told.
const socket = join(real, ".atlas", "desktop-debug.sock");
const command = ["cargo", "tauri", "dev", "--config", "tauri.dev.conf.json"];

if (has("--fresh") && !own) {
  console.error("--fresh forgets the dev state only; it does not go with --real-home");
  process.exit(2);
}
if (has("--dry-run")) {
  const plan = { command, cwd: shell, home, ownState: own, fresh: has("--fresh"), url: url.origin, debugSocket: socket };
  console.log(has("--json") ? JSON.stringify(plan) : Object.entries(plan).map(([k, v]) => `${k}: ${Array.isArray(v) ? v.join(" ") : v}`).join("\n"));
  process.exit(0);
}

const listens = (host: string) =>
  new Promise<boolean>((done) => {
    const s = connect({ host, port: Number(url.port) }, () => done(true));
    s.on("error", () => done(false)).on("connect", () => s.destroy());
  });
if ((await Promise.all(["127.0.0.1", "::1"].map(listens))).includes(true)) {
  console.error(
    `port ${url.port} is taken: Atlas Dev is already open, from this checkout or another. Stop that one first (Ctrl-C where it runs, or \`atlas stop desktop\`).`,
  );
  process.exit(1);
}

must(["bun", "scripts/setup.ts", "--quiet"], { cwd: root });
must(["cargo", "build", "-q", "-p", "atlas-cli"], { cwd: root });
if (own) prepareHome();

// An agent that opens this window is not the one who uses it: its marks and its settings stay out, else the app takes its
// person for an agent and refuses them things.
const env: Record<string, string | undefined> = { ...process.env };
for (const k of Object.keys(env))
  if (/^(ATLAS_|OMP_|PI_|CLAUDE_CODE|CODEX_)|^(AGENT|CI|CLAUDECODE|OMPCODE|OPENCODE)$/.test(k)) delete env[k];
Object.assign(env, {
  HOME: home,
  CARGO_HOME: env.CARGO_HOME ?? join(real, ".cargo"),
  RUSTUP_HOME: env.RUSTUP_HOME ?? join(real, ".rustup"),
  ATLAS_ALLOW_HOME: "1",
  ATLAS_HOSTD_DIR: join(home, ".atlas", "dev"),
  ATLAS_BIN: join(root, "target/debug", process.platform === "win32" ? "atlas.exe" : "atlas"),
  ATLAS_DEBUG_SOCK: socket,
});

console.log(`Atlas Dev: state in ${join(home, ".atlas")}; save a file in apps/desktop and the window follows`);
const app = Bun.spawn([which(command[0]!) ?? command[0]!, ...command.slice(1)], { cwd: shell, env, stdio: ["inherit", "inherit", "inherit"] });
let signalled: number | undefined;
for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143], ["SIGHUP", 129]] as const)
  process.on(signal, () => {
    signalled = code;
    app.kill(signal);
  });
const code = await app.exited;
process.exit(signalled ?? code);

/** A home whose `.atlas` is the dev app's own and whose every other entry is a link to the real one. */
function prepareHome() {
  const state = join(home, ".atlas", "desktop");
  if (has("--fresh")) rmSync(join(home, ".atlas"), { recursive: true, force: true });
  const first = !existsSync(state);
  mkdirSync(state, { recursive: true, mode: 0o700 });
  for (const name of readdirSync(real)) {
    if ([".atlas", ".atlas-dev", ".Trash", ".DS_Store"].includes(name)) continue;
    if (!lstatSync(join(home, name), { throwIfNoEntry: false })) symlinkSync(join(real, name), join(home, name));
  }
  // A fresh start shows the first run: no projects, no settings.
  if (!first || has("--fresh")) return;
  for (const file of ["projects.json", "settings.json", "theme-cache.json", "known.json"]) {
    const from = join(real, ".atlas", "desktop", file);
    if (existsSync(from)) copyFileSync(from, join(state, file));
  }
}
