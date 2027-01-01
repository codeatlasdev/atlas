// Runs every command of a plan, also after one failed: the heavy checks one after another (behind the machine-wide
// queue), the light ones one after another beside them, then a summary of each failure with the command that reruns only
// it. With --resume, a check that passed on the same bytes in the last 24 h (in any worktree of this clone), with the same
// command and toolchain, is not repeated (never a volatile one, never on a GitHub Actions runner). Also: the crate graph of the workspace (cargo metadata), which only a Rust-scoped plan needs.
import { $ } from "bun";
import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import { freeBytes, gb } from "../lib/worktrees.ts";
import { bash } from "../sh.ts";
import { recordGate, TTL_MS } from "./proof.ts";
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

export interface Result {
	id: string;
	cmd: string;
	/** `resumed`: passed in an earlier run on these bytes, not repeated. */
	status: "passed" | "failed" | "resumed";
	exit: number;
	seconds: number;
	/** Seconds of those spent waiting for the heavy queue. */
	waited: number;
	/** The command that runs only this check again. */
	rerun: string;
	/** A resumed result: which worktree proved it, and when. */
	provedBy?: Pick<Proof, "by" | "at">;
}

/** One pass of one check on one tree, in the git directory every worktree of the clone shares. */
export interface Proof {
	/** The top level of the worktree that ran the check. */
	by: string;
	at: string;
	id: string;
	/** Where it is stored; its name is the key (see `keyOf`). */
	file: string;
}

export interface Report {
	gate: string;
	/** Run with --resume: some results may be from an earlier run (`status: "resumed"`). */
	resume: boolean;
	/** 0, or the exit code of the first failed check in plan order. */
	code: number;
	seconds: number;
	/** The tree the checks ran on (`git write-tree` of the work tree, untracked files included); null outside git. */
	tree: string | null;
	results: Result[];
}

interface State {
	last?: Report;
}

const git = (cwd: string, args: string[], env?: Record<string, string | undefined>): string | null => {
	const r = Bun.spawnSync(["git", ...args], { cwd, env: env ?? process.env, stdout: "pipe", stderr: "pipe" });
	return r.exitCode === 0 ? r.stdout.toString().trim() : null;
};

/** The last report lives in the worktree's git directory: a cleanup of target/ keeps it, and no check reads it. */
function statePath(cwd: string): string | null {
	const dir = git(cwd, ["rev-parse", "--git-dir"]);
	return dir === null ? null : join(resolve(cwd, dir), "atlas-checks.json");
}

export function readState(cwd: string): State {
	const p = statePath(cwd);
	return p && existsSync(p) ? (JSON.parse(readFileSync(p, "utf8")) as State) : {};
}

/** Written to a sibling then renamed, so a reader never sees half a file. */
function writeJson(path: string, value: unknown) {
	writeFileSync(`${path}.${process.pid}.tmp`, `${JSON.stringify(value, null, 2)}\n`);
	renameSync(`${path}.${process.pid}.tmp`, path);
}

/** One file per proof in the common git directory: worktrees that finish at once never overwrite each other's. */
function proofDir(cwd: string): string | null {
	const dir = git(cwd, ["rev-parse", "--git-common-dir"]);
	return dir === null ? null : join(resolve(cwd, dir), "atlas-proofs");
}

const readProof = (file: string): Proof | undefined =>
	existsSync(file) ? { ...(JSON.parse(readFileSync(file, "utf8")) as Proof), file } : undefined;

/** Every proof the clone holds, the expired ones included (they are removed by the next pass recorded). */
export function readProofs(cwd: string): Proof[] {
	const dir = proofDir(cwd);
	if (!dir || !existsSync(dir)) return [];
	return readdirSync(dir).filter((f) => f.endsWith(".json")).flatMap((f) => readProof(join(dir, f)) ?? []);
}

function writeProof(dir: string, key: string, proof: Omit<Proof, "file">) {
	mkdirSync(dir, { recursive: true });
	for (const f of readdirSync(dir)) {
		const path = join(dir, f);
		// Another gate may remove the same expired file at once.
		if (Date.now() - (statSync(path, { throwIfNoEntry: false })?.mtimeMs ?? Date.now()) > TTL_MS) rmSync(path, { force: true });
	}
	writeJson(join(dir, `${key}.json`), proof);
}

/** The tree of the work tree as it is now (staged, unstaged and untracked, not ignored), built in a scratch index so
 * the real one is not touched. */
function treeOf(cwd: string): string | null {
	const gitDir = git(cwd, ["rev-parse", "--git-dir"]);
	if (gitDir === null) return null;
	const index = join(resolve(cwd, gitDir), `atlas-checks.index.${process.pid}`);
	const real = join(resolve(cwd, gitDir), "index");
	try {
		if (existsSync(real)) {
			copyFileSync(real, index); // keeps git's stat cache: only changed files are hashed
			// And its age: git reads again the files as new as the index, whose times (whole seconds) cannot tell an edit.
			const age = Math.floor(statSync(real).mtimeMs / 1000);
			utimesSync(index, age, age);
		}
		const env = { ...process.env, GIT_INDEX_FILE: index };
		return git(cwd, ["add", "-A"], env) === null ? null : git(cwd, ["write-tree"], env);
	} finally {
		rmSync(index, { force: true });
	}
}

/** What runs a check, beyond the tree: a toolchain update must not reuse a pass. */
function toolchain(area: string, cwd: string): string {
	const version = (argv: string[]) => {
		if (!Bun.which(argv[0]!)) return "none";
		return Bun.spawnSync(argv, { cwd, stdout: "pipe", stderr: "pipe" }).stdout.toString().trim();
	};
	const own = area === "rust" ? version(["rustc", "-vV"]) : area === "mobile" ? version(["flutter", "--version", "--machine"]) : area === "relay" ? version(["go", "version"]) : "";
	return `${process.platform} ${process.arch} bun ${Bun.version} ${own}`;
}

/** The least free disk a heavy check starts with. Below it a build dies at the linker, with an error that names no disk. */
export const MIN_FREE_HEAVY = 10 * 1024 ** 3;

export interface Opts {
	cwd: string;
	/** How to call this gate again (`bun run check`), for the rerun commands. */
	gate: string;
	dry?: boolean;
	/** Skip checks that passed on this tree in the last 24 h (never a volatile one). Off: everything runs. */
	resume?: boolean;
	/** Run just these check ids (always again). */
	only?: string[];
	env?: Record<string, string | undefined>;
	/** A pass of this run proves the tree (proof.ts): `base` is the commit the changed files were taken against, null
	 * when every check ran. Absent: nothing is proven (a list of files from stdin, no change at all). */
	proves?: { base: string | null };
	/** The free bytes of the volume of a path (tests). */
	free?: (path: string) => number;
}

/** Says so, and how to free some, when a heavy check of `cmds` would start on a disk too full for a build. */
function diskFull(cmds: Planned[], { cwd, env = process.env, free = freeBytes }: Opts): boolean {
	if (env.GITHUB_ACTIONS === "true" || !cmds.some((c) => c.heavy)) return false;
	const left = free(cwd);
	if (left >= MIN_FREE_HEAVY) return false;
	console.error(`nothing ran: ${gb(left)} free on the disk, a build needs ${gb(MIN_FREE_HEAVY)}. Run \`bun run sweep\` in a worktree of yours that is done (\`bun run status\` lists them): it deletes only what the next build makes again.`);
	return true;
}

/** Runs `cmds` (printing each; with `dry` only printing) and reports every result. */
export async function run(cmds: Planned[], opts: Opts): Promise<Report> {
	const { cwd, gate, only } = opts;
	const env = opts.env ?? process.env;
	const unknown = only?.filter((id) => !cmds.some((c) => c.id === id)) ?? [];
	if (unknown.length) throw new Error(`no such check in this run: ${unknown.join(", ")} (there are: ${cmds.map((c) => c.id).join(", ")})`);
	const selected = only ? cmds.filter((c) => only.includes(c.id)) : cmds;
	const started = Date.now();
	const atlas = Bun.which("atlas");
	const sh = bash();
	const argv = (c: Planned) => argvOf(c, sh, env, atlas);
	const queued = (c: Planned) => (argv(c)[0] === atlas ? " (heavy queue)" : "");
	const report: Report = { gate, resume: opts.resume === true, code: 0, seconds: 0, tree: null, results: [] };
	if (opts.dry) {
		for (const c of selected) console.log(`▶ ${c.id}: ${c.cmd}${queued(c)}`);
		return report;
	}
	if (diskFull(selected, opts)) return { ...report, code: 1 };

	const tree = treeOf(cwd);
	report.tree = tree;
	const path = tree === null ? null : statePath(cwd);
	const proofs = tree === null ? null : proofDir(cwd);
	const top = git(cwd, ["rev-parse", "--show-toplevel"]) ?? cwd;
	// CI proves everything itself: a proof is a file anyone on the machine can write.
	const resume = opts.resume === true && env.GITHUB_ACTIONS !== "true";
	// The diff base too: the i18n ratchets judge the files changed since it.
	const base = git(cwd, ["merge-base", "HEAD", "origin/main"]) ?? "";
	const keyOf = (c: Planned) => new Bun.CryptoHasher("sha256").update([tree, base, c.cmd, toolchain(c.area, cwd)].join("\0")).digest("hex");
	const results = new Map<string, Result>();

	const one = async (c: Planned, capture: boolean) => {
		const rerun = `${gate} --only ${c.id}`;
		const key = tree === null ? null : keyOf(c);
		const found = key && proofs && !c.volatile ? readProof(join(proofs, `${key}.json`)) : undefined;
		const proof = found && Date.now() - Date.parse(found.at) < TTL_MS ? found : undefined;
		const whose = proof && `proved by ${proof.by === top ? "this worktree" : proof.by} at ${proof.at}`;
		if (resume && !only && proof) {
			console.log(`↷ ${c.id}: resumed, ${whose} on these bytes`);
			results.set(c.id, { id: c.id, cmd: c.cmd, status: "resumed", exit: 0, seconds: 0, waited: 0, rerun, provedBy: { by: proof.by, at: proof.at } });
			return;
		}
		if (proof) console.log(`  ${c.id}: already ${whose} on these bytes; running it again (--resume would not)`);
		console.log(`▶ ${c.id}: ${c.cmd}${queued(c)}`);
		const t = Date.now();
		// The light lane runs beside the heavy one: its output is held and printed whole.
		// A queued command leaves a mark when its turn comes, so the report says how long it waited.
		const mark = argv(c)[0] === atlas && path ? `${path}.${c.id}.${process.pid}` : null;
		const marked = mark ? { ...c, cmd: `: > '${mark}'; ${c.cmd}` } : c;
		const p = Bun.spawn(argv(marked), { cwd, env, stdin: capture ? "ignore" : "inherit", stdout: capture ? "pipe" : "inherit", stderr: capture ? "pipe" : "inherit" });
		let out = "";
		if (capture) {
			const read = async (stream: ReadableStream<Uint8Array>) => {
				const decoder = new TextDecoder();
				for await (const chunk of stream) out += decoder.decode(chunk, { stream: true });
			};
			await Promise.all([read(p.stdout as ReadableStream<Uint8Array>), read(p.stderr as ReadableStream<Uint8Array>)]);
		}
		const exit = await p.exited;
		const seconds = Math.round((Date.now() - t) / 1000);
		let waited = 0;
		if (mark && existsSync(mark)) {
			waited = Math.max(0, Math.round((statSync(mark).mtimeMs - t) / 1000));
			rmSync(mark);
		}
		if (out) process.stdout.write(`── ${c.id} ──\n${out.endsWith("\n") ? out : `${out}\n`}`);
		const took = waited ? `${seconds}s, ${waited}s of it waiting for the heavy queue` : `${seconds}s`;
		console.log(exit === 0 ? `✓ ${c.id} (${took})` : `✗ ${c.id} failed (exit ${exit}) after ${took}; the other checks go on`);
		results.set(c.id, { id: c.id, cmd: c.cmd, status: exit === 0 ? "passed" : "failed", exit, seconds, waited, rerun });
		// Recorded at once, so a killed gate resumes; only when the tree is still the one the check saw.
		if (exit === 0 && key && proofs && treeOf(cwd) === tree) writeProof(proofs, key, { by: top, at: new Date().toISOString(), id: c.id });
	};
	// The light scanners of the source tree go first, and a heavy check that writes into it waits for them.
	const light = selected.filter((c) => !c.heavy).sort((a, b) => Number(!!b.tree) - Number(!!a.tree));
	let scans = light.filter((c) => c.tree).length;
	const scanned = Promise.withResolvers<void>();
	if (scans === 0) scanned.resolve();
	await Promise.all([
		(async () => {
			for (const c of light) {
				await one(c, true);
				if (c.tree && --scans === 0) scanned.resolve();
			}
		})(),
		(async () => {
			for (const c of selected.filter((x) => x.heavy)) {
				if (c.tree) await scanned.promise;
				await one(c, false);
			}
		})(),
	]);

	report.results = selected.map((c) => results.get(c.id)!);
	report.seconds = Math.round((Date.now() - started) / 1000);
	const failed = report.results.filter((r) => r.status === "failed");
	report.code = failed[0]?.exit ?? 0;
	if (path) writeJson(path, { last: report } satisfies State);
	summary(report);
	if (tree !== null && opts.proves) prove(cwd, report, { by: top, id: gate, base: opts.proves.base, partial: only !== undefined });
	return report;
}

/** Records or takes back the local proof of `report.tree` (proof.ts): never from `--only` or a tree that changed under
 * the checks; a failure takes back what the same bytes proved. */
function prove(cwd: string, report: Report, run: { by: string; id: string; base: string | null; partial: boolean }) {
	const tree = report.tree!;
	const { partial, ...proof } = run;
	if (report.code !== 0) return recordGate(cwd, tree, null);
	if (partial) return console.log("no local proof: --only runs a part (--resume proves the whole)");
	if (treeOf(cwd) !== tree) return console.log("no local proof: the work tree changed while the checks ran; run it again");
	recordGate(cwd, tree, { ...proof, at: new Date().toISOString() });
	console.log(`✓ recorded as the local proof of tree ${tree.slice(0, 8)}${git(cwd, ["rev-parse", "HEAD^{tree}"]) === tree ? " (HEAD)" : " (not HEAD: commit exactly these bytes)"}`);
}

function summary({ results, seconds, gate, resume }: Report) {
	if (results.length === 0) return;
	const ids = (status: Result["status"]) => results.filter((r) => r.status === status).map((r) => r.id);
	const failed = results.filter((r) => r.status === "failed");
	if (failed.length === 0) console.log(`✓ ${results.length} check(s) passed in ${seconds}s: ${results.map((r) => r.id).join(", ")}`);
	else {
		console.log(`✗ ${failed.length} of ${results.length} check(s) failed in ${seconds}s:`);
		for (const r of failed) console.log(`  ${r.id} (exit ${r.exit}, ${r.seconds}s): rerun only it: ${r.rerun}`);
		if (ids("passed").length) console.log(`  passed: ${ids("passed").join(", ")}`);
		console.log(`  after fixing, ${gate} runs everything again; ${gate} --resume repeats only what did not pass on the same tree`);
	}
	if (resume && ids("resumed").length) console.log(`  RESUMED, not run now (proved earlier on these bytes): ${ids("resumed").join(", ")}`);
}

/** `atlas machine queue status --json`: what a heavy check would wait for. Null without atlas. */
export function heavyQueue(): unknown {
	const atlas = Bun.which("atlas");
	if (!atlas) return null;
	const r = Bun.spawnSync([atlas, "heavy", "status", "--json"], { stdout: "pipe", stderr: "pipe" });
	return r.exitCode === 0 ? JSON.parse(r.stdout.toString()) : null;
}

/** The values of every `--only a,b` / `--only a` in `args`; undefined when there is none. */
export function onlyOf(args: string[]): string[] | undefined {
	const ids = args.flatMap((a, i) => (a === "--only" ? (args[i + 1] ?? "").split(",").filter(Boolean) : []));
	return args.includes("--only") ? ids : undefined;
}
