// migration-e2e.ts: end-to-end check of the app-id migration (id_migrate.rs) with real WebKit.
// Two throwaway bundle ids stand in for the old and the new app, so nobody's real store is read or written:
//   1. build as OLD, start an agent instance on its default store, write a localStorage key, stop
//   2. build as NEW, start it with ATLAS_MIGRATE_E2E_FROM=OLD: the app copies OLD's store before its window
//   3. the key must read back; then both stores are deleted and the normal dev app is rebuilt
// Needs macOS and a debug build. Runs heavy builds through scripts/heavy.ts.
import { closeSync, openSync, rmSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { join, resolve } from "node:path";

const root = resolve(import.meta.dir, "..");
const OLD = "br.com.codeatlas.atlas.e2eold";
const NEW = "br.com.codeatlas.atlas.e2enew";
const webkit = join(homedir(), "Library/WebKit");
const atlas = join(root, "target/debug/atlas");
const LOG = "/tmp/migration-e2e-build.log";
const agent = ["bun", "scripts/desktop-agent.ts"];

const run = (cmd: string[], env: Record<string, string> = {}) => {
  const p = Bun.spawnSync(cmd, { cwd: root, env: { ...process.env, ...env } });
  return { code: p.exitCode, out: p.stdout.toString(), err: p.stderr.toString() };
};
const exists = (path: string) => statSync(path, { throwIfNoEntry: false }) !== undefined;
const stop = () => run([...agent, "--stop", "--name", "mige2e"]);
const cleanup = () => {
  stop();
  for (const id of [OLD, NEW]) rmSync(join(webkit, id), { recursive: true, force: true });
};

function fail(message: string): never {
  console.error(message);
  process.exit(1);
}

/** A heavy command with its output in the build log. */
function heavy(cmd: string[]): boolean {
  const log = openSync(LOG, "w");
  const p = Bun.spawnSync(["bun", "scripts/heavy.ts", ...cmd], { cwd: root, stdio: ["ignore", log, log] });
  closeSync(log);
  return p.exitCode === 0;
}

function build(id: string) {
  const script = `bun scripts/setup.ts --quiet && cd crates/atlas-desktop && cargo tauri build --debug --bundles app --ci --config tauri.dev.conf.json --config '{"identifier":"${id}"}'`;
  if (!heavy(["sh", "-c", script])) fail(`build as ${id} failed: ${LOG}`);
}

/** Starts the instance with ATLAS_MIGRATE_E2E_FROM and returns the env that reaches its debug socket. */
function start(from: string): Record<string, string> {
  const r = run([...agent, "--name", "mige2e"], { ATLAS_MIGRATE_E2E_FROM: from });
  const socket = /^atlas-agent ready.*ATLAS_DEBUG_SOCK=(.*)$/m.exec(r.out + r.err)?.[1];
  if (!socket) fail("agent instance did not start");
  return { ATLAS_DEBUG_SOCK: socket };
}

process.on("exit", cleanup);
for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143]] as const) process.on(signal, () => process.exit(code));

cleanup();
const token = `migrated-${Math.floor(Date.now() / 1000)}`;
const evaluate = (env: Record<string, string>, js: string) => {
  const r = run([atlas, "desktop", "debug", "eval", js], env);
  if (r.code !== 0) fail(r.err.trim());
  return r.out.trim();
};

console.log(`1/3 old app (${OLD}) writes its preferences`);
build(OLD);
const old = start("br.com.codeatlas.atlas.e2e-nothing"); // forces the default store; nothing to migrate from
evaluate(old, `localStorage.setItem('ca-e2e-probe', '${token}'); return localStorage.getItem('ca-e2e-probe')`);
stop();
if (!exists(join(webkit, OLD))) fail(`FAIL: the old app left no store in ${webkit}/${OLD}`);

console.log(`2/3 new app (${NEW}) starts and migrates`);
build(NEW);
if (exists(join(webkit, NEW))) fail(`FAIL: ${webkit}/${NEW} existed before the first start`);
const got = evaluate(start(OLD), "return localStorage.getItem('ca-e2e-probe')");
stop();

console.log("3/3 restore the normal dev app");
if (!heavy(["bun", "run", "desktop:build:app"])) fail(`restoring the dev app failed: ${LOG}`);
if (got !== `"${token}"`) fail(`FAIL: expected "${token}", the new app read ${got}`);
console.log(`PASS: the new app read the old app's localStorage after migrating (${got})`);
