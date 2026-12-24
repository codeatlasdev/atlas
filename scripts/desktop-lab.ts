// bun run desktop:lab [--name N] [--port P] [--stop]
// Atlas Lab: the desktop frontend in your own browser (Vite + HMR) against the real backend of an isolated,
// invisible agent instance. No Atlas window ever appears; open the printed URL when you want to look, click
// yourself, or leave it to the agent. See docs/contributing.md "Atlas Lab".
import { statSync } from "node:fs";
import { join, resolve } from "node:path";
import { must, status, which } from "./lib/proc";

let name = "lab";
let port = "1421";
let stop = false;
const args = process.argv.slice(2);
for (let i = 0; i < args.length; i++) {
  const flag = args[i];
  if ((flag === "--name" || flag === "--port") && !args[i + 1]) {
    console.error(`${flag} needs a value`);
    process.exit(2);
  }
  if (flag === "--name") name = args[++i]!;
  else if (flag === "--port") port = args[++i]!;
  else if (args[i] === "--stop") stop = true;
  else {
    console.error(`unknown option ${args[i]}`);
    process.exit(2);
  }
}
const root = resolve(import.meta.dir, "..");
const agent = [process.execPath, join(root, "scripts/desktop-agent.ts")];
const stopAgent = () => status([...agent, "--stop", "--name", name], { quiet: true });
if (stop) process.exit(status([...agent, "--stop", "--name", name]));

// Reuse a running instance of that name, else start one; either way read its socket from the ready line.
const started = Bun.spawnSync([...agent, "--name", name], { cwd: root });
const out = `${started.stdout}${started.stderr}`;
let socket = /^atlas-agent ready.*ATLAS_DEBUG_SOCK=(.*)$/m.exec(out)?.[1];
socket ??= [`/private/tmp/atlas-agent-${name}/debug.sock`, `/tmp/atlas-agent-${name}/debug.sock`].find((p) =>
  statSync(p, { throwIfNoEntry: false })?.isSocket(),
);
if (!socket) {
  console.error(`could not start agent instance ${name}:\n${out.trimEnd()}`);
  process.exit(1);
}
console.log(`Atlas Lab: http://localhost:${port}  (backend: agent instance ${name})`);

// The instance lives exactly as long as the Lab: stopping it (Ctrl-C, `atlas dev` stopping the service) stops both.
const front = join(root, "apps/desktop");
let vite: Bun.Subprocess | undefined;
let signalled: number | undefined;
for (const [signal, code] of [["SIGINT", 130], ["SIGTERM", 143], ["SIGHUP", 129]] as const)
  process.on(signal, () => {
    signalled = code;
    vite?.kill();
  });
process.on("exit", stopAgent);
// The generated icon tables (gitignored) are what `bun run dev` makes first; `vite dev` alone fails on a fresh checkout.
must(["bun", "run", "icons"], { cwd: front });
vite = Bun.spawn([which("bunx") ?? "bunx", "vite", "dev"], {
  cwd: front,
  env: { ...process.env, ATLAS_DEBUG_SOCK: socket, ATLAS_LAB_INSTANCE: name, ATLAS_LAB_PORT: port },
  stdio: ["inherit", "inherit", "inherit"],
});
const code = await vite.exited;
process.exit(signalled ?? code);
