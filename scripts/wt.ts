// bun run wt:new <branch> [--from <ref>] [--dir <path>] [--json] [--dry-run]
// A locked worktree ready to work in: branch, frontend dependencies, icons, compiled messages, svelte-kit types and, on
// a copy-on-write filesystem, another worktree's finished target/ (docs/build-perf.md). Run it again to finish what a
// failed or killed run left. The target/ is cloned by `atlas work seed` (`ATLAS_BIN` picks another atlas), which leaves
// out the donor's own builds: a plain clone can run the donor's code.
// bun run wt:done <branch|dir> [--json] [--dry-run]
// bun run wt:adopt [--dry-run] [--json] [--dead-sessions]
// Moves every worktree of the repository into the home (~/.atlas/worktrees/<repo>/, or the folder of Atlas Desktop's
// Settings) with `git worktree move`, lock and reason included. One with a process inside or somebody else's lock stays and says why;
// --dead-sessions also moves those locked by an agent session proven not to be running.
// Removes a worktree only with proof that nothing is lost: clean, pushed or already on main, no process inside, no
// ignored file a command cannot make again, and the agent guard allows this session to remove it
// (scripts/lib/agent-guard). The branch stays.
// Exit 0 done; 1 a step failed or removal is refused (`reasons`); 2 usage.
import { existsSync, mkdirSync, readdirSync, realpathSync, rmdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { realCtx } from "./lib/agent-guard/context";
import { decide } from "./lib/agent-guard/decide";
import { sessionReason } from "./lib/agent-guard/locks";
import {
	againstMain, diskBytes, folderName, freeBytes, gb, git, gitOk, humanOwner, isAgent, MIN_FREE, mine, openFiles, processCwds, sessionId, sessionState,
	sh, unpushedCount, volumeOf, within, worktreeParent, worktrees, type Worktree,
} from "./lib/worktrees";

type Env = Record<string, string | undefined>;

export interface Step {
	id: string;
	/** `planned`: what --dry-run would do. `skipped`: nothing to do, or it cannot be done here (`detail` says which). */
	status: "done" | "skipped" | "failed" | "planned";
	detail: string;
	seconds: number;
}

export interface New {
	branch: string;
	dir: string;
	ready: boolean;
	steps: Step[];
}

/** The quoted form of a word, for the command the guard reads. */
const q = (s: string) => `'${s.replaceAll("'", "'\\''")}'`;

/** Why the guard refuses `command` for this caller; `undefined` when it allows it, or a person runs it. */
function guard(command: string, cwd: string, env: Env): string | undefined {
	const v = decide({ kind: "bash", command }, realCtx(cwd, env, sessionId(env)));
	return v.allow ? undefined : v.message;
}

/** A worktree whose target/ to clone: the most recently built one no cargo holds open. */
async function donor(all: Worktree[], dir: string): Promise<string | undefined> {
	const built = all
		.filter((w) => w.path !== dir && existsSync(join(w.path, "target", "debug")))
		.map((w) => ({ path: w.path, at: statSync(join(w.path, "target", "debug")).mtimeMs }))
		.sort((a, b) => b.at - a.at);
	for (const { path } of built) {
		const target = join(path, "target");
		// Cargo holds `.cargo-lock` open while it builds into a profile; a half-built tree is not cloned.
		const locks = readdirSync(target).map((p) => join(target, p, ".cargo-lock")).filter((p) => existsSync(p));
		if (!locks.length || (await sh(["lsof", "-w", "-t", ...locks], { timeout: 10_000 })).code === 1) return path;
	}
	return undefined;
}

/** `parent/name`, or `name-2`, `name-3`… while something is there or `taken` says so. */
function freeDir(parent: string, name: string, taken: (dir: string) => boolean = () => false): string {
	const used = (dir: string) => taken(dir) || (existsSync(dir) && readdirSync(dir).length > 0);
	let dir = join(parent, name);
	for (let k = 2; used(dir); k++) dir = join(parent, `${name}-${k}`);
	return dir;
}

/** Keeps Spotlight out of the checkouts, as Atlas does. */
function unindexed(...dirs: string[]) {
	if (process.platform !== "darwin") return;
	for (const dir of dirs) writeFileSync(join(dir, ".metadata_never_index"), "");
}

export async function create(cwd: string, branch: string, opts: { from?: string; dir?: string; dry?: boolean; env?: Env; free?: (path: string) => number } = {}): Promise<New> {
	const env = opts.env ?? process.env;
	const steps: Step[] = [];
	const all = await worktrees(cwd);
	const main = all[0]!.path;
	const existing = all.find((w) => w.branch === branch);
	const home = worktreeParent(main, env);
	const dir = existing?.path ?? (opts.dir ? resolve(cwd, opts.dir) : freeDir(home.parent, folderName(branch)));

	/** Runs one step unless it is planned only or an earlier one failed. `work` returns what it did, or `null`. */
	const step = async (id: string, plan: string, work: () => Promise<{ skipped: string } | string>) => {
		if (steps.some((s) => s.status === "failed")) return;
		if (opts.dry) return void steps.push({ id, status: "planned", detail: plan, seconds: 0 });
		const t = Date.now();
		let status: Step["status"] = "done";
		let detail: string;
		try {
			const r = await work();
			if (typeof r === "string") detail = r;
			else [status, detail] = ["skipped", r.skipped];
		} catch (e) {
			[status, detail] = ["failed", (e as Error).message];
		}
		steps.push({ id, status, detail, seconds: Math.round((Date.now() - t) / 100) / 10 });
	};

	await step("worktree", `${existing ? "use" : "add"} ${dir}`, async () => {
		if (existing) {
			if (existing.main) throw new Error(`${branch} is checked out in the primary checkout ${existing.path}; switch that one away first`);
			if (existing.lock !== undefined && !mine(existing.lock, env)) throw new Error(`${branch} is in ${existing.path}, held by "${existing.lock}": not yours to set up`);
			return { skipped: `${branch} already has ${dir}` };
		}
		const free = (opts.free ?? freeBytes)(dir);
		if (free < MIN_FREE) throw new Error(`${gb(free)} free on the volume of ${dir}: a checkout needs ${gb(MIN_FREE)}; free some first (bun run status shows what worktrees hold)`);
		if (existsSync(dir) && readdirSync(dir).length) throw new Error(`${dir} exists and is not this branch's worktree; pass --dir`);
		const session = sessionId(env);
		if (!session && isAgent(env)) throw new Error("this agent's session id is not known, so the worktree cannot be locked for it: git worktree add --lock --reason \"owner=session:<id> <name>\" …");
		const has = async (ref: string) => (await git(cwd, "rev-parse", "--verify", "-q", ref)).code === 0;
		const fetched = await sh(["git", "-C", cwd, "fetch", "--quiet", "origin"], { timeout: 30_000, env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } });
		const reason = session ? sessionReason(session, "wt:new") : `${humanOwner()} wt:new`;
		const local = await has(`refs/heads/${branch}`);
		if (local && opts.from) throw new Error(`${branch} exists already; --from only starts a new branch`);
		const from = opts.from ?? ((await has(`refs/remotes/origin/${branch}`)) ? `origin/${branch}` : "origin/main");
		const tail = local ? [dir, branch] : ["--no-track", "-b", branch, dir, from];
		const args = ["worktree", "add", "--lock", "--reason", reason, ...tail];
		const refused = session ? guard(`git ${args.map(q).join(" ")}`, cwd, env) : undefined;
		if (refused) throw new Error(refused);
		await gitOk(cwd, ...args);
		if (!opts.dir) unindexed(home.workspace, home.parent);
		return `${local ? `checked out ${branch}` : `${branch} from ${from}`}, locked "${reason}"${fetched.code === 0 ? "" : " (could not fetch: the start may be old)"}`;
	});

	const bun = async (at: string, ...args: string[]) => {
		const r = await sh([process.execPath, ...args], { cwd: join(dir, at) });
		if (r.code !== 0) throw new Error(`bun ${args.join(" ")} in ${at}: ${(r.err || r.out).split("\n").slice(-8).join("\n")}`);
	};
	const has = (file: string) => existsSync(join(dir, file));
	const none = (what: string) => ({ skipped: `no ${what} in this repository` });

	await step("deps", "bun install --frozen-lockfile (root, apps/desktop, scripts/i18n)", async () => {
		const dirs = [".", "apps/desktop", "scripts/i18n"].filter((d) => has(join(d, "bun.lock")));
		if (!dirs.length) return none("bun.lock");
		await Promise.all(dirs.map((d) => bun(d, "install", "--frozen-lockfile")));
		return dirs.join(", ");
	});
	const desktop = opts.dry || has("apps/desktop/package.json");
	await step("desktop", "icons, compiled messages and svelte-kit types of apps/desktop", async () => {
		if (!desktop) return none("apps/desktop");
		await bun("apps/desktop", "run", "icons");
		await bun("apps/desktop", "run", "i18n:compile");
		await bun("apps/desktop", "x", "svelte-kit", "sync");
		return "icons, messages, types";
	});
	await step("target", "clone another worktree's finished target/ (copy-on-write)", async () => {
		const to = join(dir, "target");
		if (existsSync(to) && readdirSync(to).length) return { skipped: "target/ is there already" };
		const from = await donor(all, dir);
		if (!from) return { skipped: "no finished target/ to clone: the first build is cold" };
		// An empty one, left by a tool, would count as there already.
		if (existsSync(to)) rmdirSync(to);
		const r = await sh([env.ATLAS_BIN ?? "atlas", "wt", "seed", "--from", from, "--to", dir], { timeout: 300_000 });
		if (r.code !== 0) return { skipped: `\`atlas work seed\` failed, update atlas (${r.err.split("\n")[0]}): the first build is cold` };
		const report = JSON.parse(r.out) as { seeded: string[]; skipped: [string, { reason: string; detail?: string }][] };
		if (report.seeded.includes("target")) return `cloned from ${from}, without its own builds`;
		const why = report.skipped[0]?.[1];
		return { skipped: `target/ of ${from} not cloned (${why?.detail ?? why?.reason}): the first build is cold` };
	});

	return { branch, dir, ready: !opts.dry && steps.every((s) => s.status !== "failed"), steps };
}

/** Ignored paths a command or a tool writes again. Anything else ignored (.env, *.local, unknown) stops a removal. */
const REGENERABLE =
	/(^|\/)(target|\.target\.atlas-seeding|node_modules|\.svelte-kit|\.astro|\.wrangler|\.turbo|dist|build|coverage|__pycache__|\.dart_tool|\.logs)\/$|(^|\/)(\.DS_Store|[^/]+\.(tsbuildinfo|pyc|g\.dart|freezed\.dart))$|^apps\/mobile\/lib\/l10n\/|^apps\/desktop\/\.i18n\/$|^crates\/atlas-desktop\/gen\/$|^apps\/desktop\/src\/.+\.gen\.(ts|json)$|^apps\/desktop\/(src\/lib\/(paraglide|icon-data)\/|[^/]*paraglide[^/]*\/)|(^|\/)project\.inlang\/(cache\/|\.gitignore$|\.meta\.json$|project_id$|README\.md$)|(^|\/)messages\/en-XA\.json$/;

export interface Done {
	branch?: string;
	dir: string;
	removed: boolean;
	/** Why it stays. */
	reasons: string[];
	/** What `du` counted: APFS clones share blocks, so the disk freed is at most this. */
	bytes: number | null;
}

export async function done(cwd: string, which: string, opts: { dry?: boolean; env?: Env } = {}): Promise<Done> {
	const env = opts.env ?? process.env;
	const all = await worktrees(cwd);
	const asPath = existsSync(resolve(cwd, which)) ? realpathSync(resolve(cwd, which)) : undefined;
	const w = all.find((t) => t.branch === which) ?? all.find((t) => t.path === asPath);
	if (!w) return { dir: which, removed: false, reasons: [`no worktree has the branch or directory ${which}`], bytes: null };
	const base = { ...(w.branch ? { branch: w.branch } : {}), dir: w.path };
	if (w.main) return { ...base, removed: false, reasons: ["it is the primary checkout"], bytes: null };

	const reasons: string[] = [];
	const fetch = await sh(["git", "-C", cwd, "fetch", "--quiet", "--prune", "origin"], { timeout: 30_000, env: { ...process.env, GIT_TERMINAL_PROMPT: "0" } });
	const [status, unpushed, main, procs] = await Promise.all([
		gitOk(w.path, "status", "--porcelain=v2", "--ignored"),
		unpushedCount(w.path, "HEAD"),
		againstMain(w.path, w.head).catch(() => undefined),
		processCwds(),
	]);
	const lines = status ? status.split("\n") : [];
	const changed = lines.filter((l) => !l.startsWith("! "));
	const odd = lines.filter((l) => l.startsWith("! ")).map((l) => l.slice(2)).filter((p) => !REGENERABLE.test(p));
	if (changed.length) reasons.push(`${changed.length} uncommitted or untracked file(s): git -C ${w.path} status`);
	if (odd.length) reasons.push(`ignored files no command makes again (move or delete them yourself): ${odd.slice(0, 10).join(", ")}${odd.length > 10 ? ` and ${odd.length - 10} more` : ""}`);
	const nested = all.filter((t) => t !== w && within(w.path, t.path));
	if (nested.length) reasons.push(`${nested.length} other worktree(s) inside it, removed with it (bun run wt:done them first): ${nested.map((t) => t.path).join(", ")}`);
	const onMain = main?.onMain === "new" || main?.onMain === "yes";
	if (unpushed && !onMain) reasons.push(`${unpushed} commit(s) neither pushed nor on main${fetch.code === 0 ? "" : " (origin could not be fetched)"}`);
	if (typeof procs === "string") reasons.push(`cannot tell whether a process is inside: ${procs}`);
	else {
		const inside = procs.filter((p) => within(w.path, p.cwd));
		if (inside.length) reasons.push(`${inside.length} process(es) inside it (pid ${inside.map((p) => p.pid).join(", ")})`);
	}
	// The same decision the hooks make for this command; unlocking first is how an owner removes a locked worktree. The
	// guard is about agents and knows no person as an owner, so a person's own `wt:new` lock is theirs to remove.
	const person = !isAgent(env) && !sessionId(env) && mine(w.lock, env);
	const refused = person ? undefined : guard(`git worktree unlock ${q(w.path)} && git worktree remove ${q(w.path)}`, cwd, env);
	if (refused) reasons.push(refused);

	const du = await diskBytes(w.path, 60_000);
	const bytes = typeof du === "number" ? du : null;
	if (reasons.length || opts.dry) return { ...base, removed: false, reasons, bytes };

	if (w.lock !== undefined) await gitOk(cwd, "worktree", "unlock", w.path);
	// Never --force: git's own refusal of a worktree that changed meanwhile is the answer.
	const r = await git(cwd, "worktree", "remove", w.path);
	if (r.code !== 0) {
		if (w.lock !== undefined) await git(cwd, "worktree", "lock", "--reason", w.lock, w.path);
		return { ...base, removed: false, reasons: [r.err || r.out], bytes };
	}
	return { ...base, removed: true, reasons: [], bytes };
}

export interface Adopted {
	path: string;
	/** Where it goes, or went. */
	to: string;
	branch?: string;
	moved: boolean;
	/** Why it stays. */
	reasons: string[];
}

export interface Adoption {
	home: string;
	/** Every worktree of the repository outside the home. */
	worktrees: Adopted[];
}

export async function adopt(cwd: string, opts: { dry?: boolean; deadSessions?: boolean; env?: Env; device?: (path: string) => number } = {}): Promise<Adoption> {
	const env = opts.env ?? process.env;
	const device = opts.device ?? volumeOf;
	const all = await worktrees(cwd);
	const main = all[0]!.path;
	const { workspace, parent } = worktreeParent(main, env);
	// Deepest first: a worktree inside another one leaves before its host is looked at.
	const outside = all.filter((w) => !w.main && !within(existsSync(parent) ? realpathSync(parent) : parent, w.path)).sort((a, b) => b.path.length - a.path.length);
	const [procs, open] = await Promise.all([processCwds(), outside.some((w) => w.lock?.startsWith("owner=session:")) ? openFiles() : []]);
	const person = !isAgent(env) && !sessionId(env);
	const chosen = new Set<string>();
	const left = new Set(all.map((w) => w.path));
	const out: Adopted[] = [];
	for (const w of outside) {
		const prefix = `${basename(main)}-wt-`;
		const own = basename(w.path);
		const to = freeDir(parent, folderName(own.startsWith(prefix) ? own.slice(prefix.length) : own), (d) => chosen.has(d));
		chosen.add(to);
		const reasons: string[] = [];
		if (typeof procs === "string") reasons.push(`cannot tell whether a process is inside: ${procs}`);
		else {
			const inside = procs.filter((p) => within(w.path, p.cwd));
			if (inside.length) reasons.push(`${inside.length} process(es) inside it (pid ${inside.map((p) => p.pid).join(", ")})`);
		}
		if (w.lock !== undefined && !mine(w.lock, env)) {
			const session = /^owner=session:(\S+)/.exec(w.lock)?.[1];
			const state = session ? sessionState(session, open, env) : undefined;
			const why = `locked "${w.lock}"`;
			if (!session) reasons.push(`${why}: only its owner unlocks it`);
			else if (state === "alive") reasons.push(`${why}: that session is running`);
			else if (state === "unknown") reasons.push(`${why}: cannot tell whether that session is dead`);
			else if (!opts.deadSessions) reasons.push(`${why}: that session is not running; --dead-sessions moves it`);
		}
		const nested = [...left].filter((p) => p !== w.path && within(w.path, p));
		if (nested.length) reasons.push(`other worktree(s) inside it: ${nested.join(", ")}`);
		if (device(w.path) !== device(parent)) reasons.push(`on another volume than ${parent}: git worktree move cannot cross volumes (remove it with wt:done and make it again)`);
		if (!person && !reasons.length) {
			const refused = guard(`git worktree move ${q(w.path)} ${q(to)}`, cwd, env);
			if (refused) reasons.push(refused);
		}
		let moved = false;
		if (!reasons.length) {
			left.delete(w.path);
			if (!opts.dry) {
				mkdirSync(parent, { recursive: true });
				unindexed(workspace, parent);
				// Twice forced is how git moves a locked worktree; the lock and its reason stay with it.
				const r = await git(cwd, "worktree", "move", ...(w.lock === undefined ? [] : ["-f", "-f"]), w.path, to);
				if (r.code === 0) moved = true;
				else {
					left.add(w.path);
					reasons.push(r.err || r.out);
				}
			}
		}
		out.push({ path: w.path, to, ...(w.branch ? { branch: w.branch } : {}), moved, reasons });
	}
	return { home: parent, worktrees: out };
}

function usage(): never {
	console.error("usage: bun run wt:new <branch> [--from <ref>] [--dir <path>] [--json] [--dry-run]\n       bun run wt:done <branch|dir> [--json] [--dry-run]\n       bun run wt:adopt [--dry-run] [--json] [--dead-sessions]");
	process.exit(2);
}

async function cli(argv: string[]): Promise<number> {
	const [command, ...rest] = argv;
	const flags: Record<string, string> = {};
	const names: string[] = [];
	let json = false;
	let dry = false;
	let deadSessions = false;
	for (let i = 0; i < rest.length; i++) {
		const a = rest[i]!;
		if (a === "--json") json = true;
		else if (a === "--dry-run") dry = true;
		else if (command === "adopt" && a === "--dead-sessions") deadSessions = true;
		else if (command === "new" && (a === "--from" || a === "--dir")) flags[a.slice(2)] = rest[++i] || usage();
		else if (a.startsWith("-")) usage();
		else names.push(a);
	}
	const [name, extra] = names;
	if (command === "adopt") {
		if (name) usage();
		const r = await adopt(process.cwd(), { dry, deadSessions });
		if (json) console.log(JSON.stringify(r, null, 2));
		else {
			for (const w of r.worktrees) {
				if (w.reasons.length) console.log(`✗ ${w.path}\n${w.reasons.map((x) => `  - ${x}`).join("\n")}`);
				else console.log(`${w.moved ? "✓ moved" : "· would move"} ${w.path} -> ${w.to}`);
			}
			const free = r.worktrees.filter((w) => !w.reasons.length).length;
			console.log(`${r.worktrees.length} outside ${r.home}: ${free} ${dry ? "can move" : "moved"}, ${r.worktrees.length - free} stay`);
		}
		return 0;
	}
	if (!name || extra) usage();
	if (command === "new") {
		const r = await create(process.cwd(), name, { ...flags, dry });
		if (json) console.log(JSON.stringify(r, null, 2));
		else {
			for (const s of r.steps) console.log(`${s.status === "failed" ? "✗" : s.status === "done" ? "✓" : "·"} ${s.id}: ${s.detail}${s.seconds ? ` (${s.seconds} s)` : ""}`);
			console.log(r.ready ? `ready: cd ${r.dir}` : dry ? `would make ${r.dir}` : `not ready: fix the above and run it again (it resumes)`);
		}
		return r.ready || dry ? 0 : 1;
	}
	if (command === "done") {
		const r = await done(process.cwd(), name, { dry });
		if (json) console.log(JSON.stringify(r, null, 2));
		else {
			const size = r.bytes === null ? "size unknown" : `${gb(r.bytes)} by du; cloned blocks are shared, so less may be freed`;
			if (r.removed) console.log(`✓ removed ${r.dir} (${size})${r.branch ? `; the branch ${r.branch} is kept` : ""}`);
			else if (!r.reasons.length) console.log(`would remove ${r.dir} (${size})`);
			else console.log(`✗ kept ${r.dir}:\n${r.reasons.map((x) => `  - ${x}`).join("\n")}`);
		}
		return r.reasons.length ? 1 : 0;
	}
	usage();
}

if (import.meta.main) {
	try {
		process.exit(await cli(process.argv.slice(2)));
	} catch (e) {
		console.error(`✗ ${(e as Error).message}`);
		process.exit(2);
	}
}
