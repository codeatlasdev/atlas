// Runs a plan's commands one after another and stops at the first failure, saying which check failed and the exact
// command to rerun. Also: the crate graph of the workspace (cargo metadata), which only a Rust-scoped plan needs.
import { $ } from "bun";
import { bash } from "../sh.ts";
import type { Graph, Planned } from "./plan.ts";

interface Package {
	name: string;
	dependencies: { name: string }[];
	targets: { kind: string[] }[];
}

/** Target kinds that are not a library: a package with only these has no doctests. */
const NOT_LIB = new Set(["bin", "example", "test", "bench", "custom-build"]);

/** The crate graph of the workspace and which packages have a library target (a `lib`, `rlib`, `proc-macro`... kind;
 * a package with both a lib and a bin counts). From `cargo metadata --no-deps` run in `cwd`. */
export async function workspaceMeta(cwd?: string): Promise<{ graph: Graph; libs: Set<string> }> {
	const meta = JSON.parse(await $`cargo metadata --no-deps --format-version 1`.cwd(cwd ?? process.cwd()).quiet().text());
	const packages: Package[] = meta.packages;
	const names = new Set(packages.map((p) => p.name));
	return {
		graph: Object.fromEntries(packages.map((p) => [p.name, [...new Set(p.dependencies.map((d) => d.name).filter((d) => names.has(d)))]])),
		libs: new Set(packages.filter((p) => p.targets.some((t) => t.kind.some((k) => !NOT_LIB.has(k)))).map((p) => p.name)),
	};
}

/**
 * The argv that runs check `c`. A heavy check on a dev machine with `atlas` waits its turn in the machine-wide heavy
 * queue (`atlas run --heavy`): the gate of several worktrees or agents at once used to start a cargo build and a 12-worker
 * desktop suite each, and froze a 24 GB laptop. `ATLAS_HEAVY_JOB=1` goes to the command too, so a script inside it that
 * queues itself (the desktop suite) uses this slot whatever the installed atlas's age. Not on a GitHub Actions runner (one
 * job per runner; not `CI`, which coding agents set in their shells), not inside a heavy job already. Pure, for tests.
 */
export function argvOf(c: Pick<Planned, "id" | "cmd" | "heavy">, sh: string, env: Record<string, string | undefined>, atlas: string | null): string[] {
	if (!c.heavy || !atlas || env.GITHUB_ACTIONS === "true" || env.ATLAS_HEAVY_JOB) return [sh, "-c", c.cmd];
	return [atlas, "run", "--heavy", "--label", `check:${c.id}`, "--", "env", "ATLAS_HEAVY_JOB=1", sh, "-c", c.cmd];
}

/** Runs `cmds` (printing each; with `dry` only printing) and returns the exit code: 0, or the failing command's. */
export async function run(cmds: Planned[], dry: boolean, cwd: string): Promise<number> {
	const started = Date.now();
	const atlas = Bun.which("atlas");
	for (const c of cmds) {
		const argv = argvOf(c, bash(), process.env, atlas);
		console.log(`▶ ${c.id}: ${c.cmd}${argv[0] === atlas ? " (heavy queue)" : ""}`);
		if (dry) continue;
		const t = Date.now();
		const p = Bun.spawn(argv, { cwd, stdio: ["inherit", "inherit", "inherit"] });
		const code = await p.exited;
		if (code !== 0) {
			console.error(`✗ ${c.id} failed (exit ${code}) after ${Math.round((Date.now() - t) / 1000)}s. Rerun only it: ${c.cmd}`);
			return code;
		}
	}
	if (!dry && cmds.length > 0) {
		console.log(`✓ ${cmds.length} check(s) passed in ${Math.round((Date.now() - started) / 1000)}s: ${cmds.map((c) => c.id).join(", ")}`);
	}
	return 0;
}
