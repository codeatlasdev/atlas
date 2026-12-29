// bun run check [--only <id,…>] [--resume] [--dry-run] [--json]
// The gate: every check of scripts/checks/map.ts that can run on this machine. All of them run, also after one failed:
// heavy ones one after another behind the machine-wide queue, light ones beside them (scripts/checks/run.ts). --resume
// skips what passed on these bytes, in any worktree (never the final gate before a push of a batch); --only runs the named ones.
// --json prints what it would run, the checks only CI can run and the last run's report (`last`), and runs nothing;
// --dry-run lists the commands.
// `bun run check:changed` is the same map restricted to what your changes affect.
import { dirname } from "node:path";
import { ciOnly, plan } from "./checks/plan.ts";
import { heavyQueue, onlyOf, readProofs, readState, run } from "./checks/run.ts";
import { checkFlags } from "./lib/flags.ts";

const args = process.argv.slice(2);
checkFlags(import.meta.path, args, { only: { type: "string", multiple: true }, resume: { type: "boolean" }, "dry-run": { type: "boolean" }, json: { type: "boolean" } });
const root = dirname(import.meta.dir);
const p = plan(undefined);
if (args.includes("--json")) {
	console.log(JSON.stringify({ commands: p.commands.map(({ id, area, cmd }) => ({ id, area, cmd })), ciOnly: ciOnly(), last: readState(root).last ?? null, proofs: readProofs(root), queue: heavyQueue() }, null, 2));
	process.exit(0);
}
const { code } = await run(p.commands, { cwd: root, gate: "bun run check", proves: { base: null }, dry: args.includes("--dry-run"), resume: args.includes("--resume"), only: onlyOf(args) });
if (code === 0) {
	console.log(`CI also runs, on machines this one is not: ${ciOnly().map((k) => k.id).join(", ")} (bun run check --json says why)`);
}
process.exit(code);
