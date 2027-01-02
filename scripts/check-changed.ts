// bun run check:changed [--base <ref>] [--only <id,…>] [--resume] [--dry-run] [--json] [--stdin] [--all] [--no-windows]
// The edit-loop gate: runs only the checks the changed files can affect, from the same map as `bun run check` and CI
// (scripts/checks/map.ts), with the tests of what changed and of its callers in place of the whole suites. A pass is
// the local proof pr:merge demands (scripts/checks/proof.ts); `bun run check` runs everything.
// Changed = committed since the merge base (scripts/lib/base.ts: --base, default origin/main), plus staged, unstaged and
// untracked. No usable base means everything runs (the reason is printed). A path no area claims stops it with exit 2
// and the line to add: running the whole workspace for a file nobody mapped cost 15 minutes of Rust on a site change.
//
//   Every planned check runs, also after one failed, with --resume skipping what any worktree proved on these bytes
//   (scripts/checks/run.ts; --only runs the named ones).
//
//   --dry-run   print the commands and why each runs; run nothing
//   --json      print the plan as JSON (what would run and why); run nothing. Also the `affected:` plugin of atlas.yaml
//               (MCP tool atlas_affected): `tasks`, `tests`, `routes`, `builds` are its contract, and `checks` is what
//               `atlas work check` runs.
//   --all       every check, whatever changed
//   --stdin     the changed files come from stdin, one per line, instead of git (what the plugin passes)
import { dirname } from "node:path";
import { type DiffBase, resolveBase } from "./lib/base.ts";
import { ciOnly, classify, plan } from "./checks/plan.ts";
import { heavyQueue, onlyOf, readProofs, readState, run, workspaceMeta } from "./checks/run.ts";
import { checkFlags } from "./lib/flags.ts";

const root = dirname(import.meta.dir);
const args = process.argv.slice(2);
checkFlags(import.meta.path, args, {
	base: { type: "string" },
	only: { type: "string", multiple: true },
	resume: { type: "boolean" },
	"dry-run": { type: "boolean" },
	json: { type: "boolean" },
	stdin: { type: "boolean" },
	all: { type: "boolean" },
	"no-windows": { type: "boolean" },
});
const flag = (name: string) => args.includes(name);

let files: string[] | undefined;
let base: DiffBase | undefined;
if (flag("--all")) {
	// Unknown files: everything runs.
} else if (flag("--stdin")) {
	files = (await Bun.stdin.text()).split(/\r?\n/).filter(Boolean);
} else {
	try {
		base = resolveBase(root, process.env, args.includes("--base") ? args[args.indexOf("--base") + 1] : undefined);
	} catch (e) {
		console.error(`✗ ${(e as Error).message}`);
		process.exit(2);
	}
	files = base?.touched;
}

// Only a change confined to some crates needs the crate graph.
const c = classify(files);
const meta = c.areas.rust!.on && c.everything === null ? await workspaceMeta() : { graph: {}, libs: undefined };
// cargo-xwin present and not on Windows (which runs the real thing): also lint the Windows target.
const windows = process.platform !== "win32" && Bun.which("cargo-xwin") !== null && !flag("--no-windows");
const p = plan(files, meta.graph, { windows, libs: meta.libs && [...meta.libs] });

if (flag("--json")) {
	const rust = p.commands.filter((x) => x.area === "rust");
	console.log(
		JSON.stringify(
			{
				base: base ? { ref: base.ref, mode: base.mode, mergeBase: base.mb } : null,
				files: files ?? null,
				everything: p.everything,
				areas: p.areas,
				ignored: p.ignored,
				unclaimed: p.unclaimed,
				workspace: p.workspace,
				crates: p.crates,
				commands: p.commands,
				ciOnly: ciOnly(p),
				last: readState(root).last ?? null,
				// Passes any worktree of this clone recorded (--resume takes the matching ones).
				proofs: readProofs(root),
				// Who holds and who waits in the heavy queue now (null without atlas).
				queue: heavyQueue(),
				// `atlas work check` runs these. A heavy check that writes into the source tree runs alone, after the rest.
				checks: p.commands.map((x) => ({ id: x.id, run: x.cmd, why: x.why, heavy: x.heavy, volatile: x.volatile, writes: x.heavy && x.tree })),
				// The atlas_affected contract.
				tasks: [],
				tests: p.commands.map((x) => x.cmd),
				routes: [],
				builds: p.crates,
				steps: p.commands.filter((x) => !rust.includes(x)).map((x) => x.cmd),
			},
			null,
			2,
		),
	);
	process.exit(0);
}

if (p.unclaimed.length) {
	console.error(`✗ ${p.unclaimed.length} changed file(s) match no area of scripts/checks/map.ts, so what to check is unknown:`);
	for (const f of p.unclaimed) console.error(`  ${f}`);
	console.error("Add a glob to the area that reads them in scripts/checks/map.ts (IGNORE if no check does), then run this again.");
	console.error("To run every check anyway: bun run check:changed --all");
	process.exit(2);
}

const dry = flag("--dry-run");
if (process.platform !== "win32" && !windows && !flag("--no-windows")) {
	console.log("(no Windows lint: install cargo-xwin, plus clang and lld, to catch Windows-only errors here)");
}
console.log(files ? `${files.length} changed file(s) since ${base ? `${base.ref} (${base.mode})` : "stdin"}` : "changed files unknown");
if (p.everything) console.log(`everything runs: ${p.everything}${files ? "" : " (pass --base <ref>, or git fetch origin main)"}`);
if (p.commands.length === 0) console.log("nothing to check");
for (const x of p.commands) if (dry) console.log(`  ${x.id}: ${x.why.join("; ")}`);
const baseArg = args.includes("--base") ? ` --base ${args[args.indexOf("--base") + 1]}` : "";
// Without a base everything ran; a list from stdin, or no change at all, proves nothing.
const proves = flag("--stdin") || files?.length === 0 ? undefined : { base: base?.mb ?? null };
const { code } = await run(p.commands, { cwd: root, gate: `bun run check:changed${baseArg}`, proves, dry, resume: flag("--resume"), only: onlyOf(args) });
if (code === 0 && !dry) console.log("✓ changed checks passed (the whole suites are in bun run check, for a release)");
process.exit(code);
