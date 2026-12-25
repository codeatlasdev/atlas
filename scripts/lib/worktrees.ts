// What `bun run status` and `bun run wt:new|wt:done` read about worktrees: live from git and the OS, never stored.
// A read that fails is `undefined` or a thrown reason, so a caller says it could not know instead of guessing.
import { existsSync, readdirSync, readFileSync, readlinkSync, realpathSync } from "node:fs";
import { userInfo } from "node:os";
import { sep } from "node:path";
import { rootSession, sessionHeader } from "./agent-guard/locks";

export interface Ran {
	code: number;
	out: string;
	err: string;
}

/** Runs a command; a binary that cannot start is 127 and one that outlives `timeout` ms is 124, never a throw. */
export async function sh(cmd: string[], opts: { cwd?: string; timeout?: number; env?: Record<string, string | undefined> } = {}): Promise<Ran> {
	try {
		const p = Bun.spawn(cmd, { ...opts, stdin: "ignore", stdout: "pipe", stderr: "pipe", killSignal: "SIGKILL" });
		const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
		if (p.signalCode === "SIGKILL" && opts.timeout) return { code: 124, out: out.trim(), err: `no answer in ${opts.timeout / 1000} s` };
		return { code, out: out.trim(), err: err.trim() };
	} catch (e) {
		return { code: 127, out: "", err: `cannot run ${cmd[0]}: ${(e as Error).message}` };
	}
}

/** `git -C dir …`, never taking another worktree's index lock. */
export const git = (dir: string, ...args: string[]) => sh(["git", "--no-optional-locks", "-C", dir, ...args]);

export async function gitOk(dir: string, ...args: string[]): Promise<string> {
	const r = await git(dir, ...args);
	if (r.code !== 0) throw new Error(`git ${args.slice(0, 2).join(" ")} in ${dir}: ${r.err || r.out || `exit ${r.code}`}`);
	return r.out;
}

export interface Worktree {
	/** Real path. */
	path: string;
	head: string;
	/** `undefined` on a detached head. */
	branch?: string;
	/** `undefined` when not locked; `""` when locked without a reason. */
	lock?: string;
	/** The primary checkout (git's first entry). */
	main: boolean;
}

/** Every worktree whose directory exists; git's records of removed directories are left out. */
export async function worktrees(cwd: string): Promise<Worktree[]> {
	const out = await gitOk(cwd, "worktree", "list", "--porcelain");
	const all = out.split("\n\n").flatMap((block, i) => {
		const lines = block.split("\n");
		const field = (name: string) => lines.find((l) => l === name || l.startsWith(`${name} `))?.slice(name.length + 1);
		const path = field("worktree");
		if (path === undefined || !existsSync(path)) return [];
		const branch = field("branch")?.replace(/^refs\/heads\//, "");
		const lock = field("locked");
		return [{ path: realpathSync(path), head: field("HEAD") ?? "", ...(branch ? { branch } : {}), ...(lock === undefined ? {} : { lock }), main: i === 0 }];
	});
	return all;
}

export interface ProcessCwd {
	pid: number;
	parent: number;
	cwd: string;
}

/** The working directory of every process of this user but this command and what it started (its own `git -C` runs
 * inside the very worktree asked about), or why they cannot be listed. */
export async function processCwds(): Promise<ProcessCwd[] | string> {
	const found: ProcessCwd[] = [];
	if (process.platform === "linux") {
		for (const pid of readdirSync("/proc")) {
			if (!/^\d+$/.test(pid)) continue;
			try {
				// "pid (comm) state ppid …", and comm may hold spaces or parentheses.
				const stat = readFileSync(`/proc/${pid}/stat`, "utf8");
				found.push({ pid: Number(pid), parent: Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]), cwd: readlinkSync(`/proc/${pid}/cwd`) });
			} catch {
				// another user's, or gone
			}
		}
	} else {
		// -a -u: only this user's processes (the only ones it can read), a quarter faster. -F R: the parent's pid.
		const r = await sh(["lsof", "-w", "-n", "-P", "-a", "-u", String(userInfo().uid), "-d", "cwd", "-F", "pRn"], { timeout: 15_000 });
		// lsof exits 1 for warnings too; a listing with nothing in it is not an answer (this process has a cwd).
		if (!r.out || r.code === 124) return r.err || `lsof exit ${r.code}`;
		let pid = 0;
		let parent = 0;
		for (const line of r.out.split("\n")) {
			if (line.startsWith("p")) pid = Number(line.slice(1));
			else if (line.startsWith("R")) parent = Number(line.slice(1));
			else if (line.startsWith("n")) found.push({ pid, parent, cwd: line.slice(1) });
		}
	}
	const own = new Set([process.pid]);
	for (let grew = true; grew; ) {
		grew = false;
		for (const p of found) if (own.has(p.parent) && !own.has(p.pid)) grew = !!own.add(p.pid);
	}
	return found.filter((p) => !own.has(p.pid));
}

export const within = (dir: string, path: string) => path === dir || path.startsWith(dir + sep);

export interface AgainstMain {
	/** Commits of `head` that `origin/main` does not have. */
	ahead: number;
	behind: number;
	/** Files that conflict when `origin/main` is merged into `head`; empty when it merges cleanly. */
	conflicts: string[];
	/** `new`: no commit of its own. `yes`: merging would add nothing, so its content is on main (a squash included). */
	onMain: "new" | "yes" | "no";
}

export async function againstMain(repo: string, head: string, base = "origin/main"): Promise<AgainstMain> {
	const [counts, merge, mainTree] = await Promise.all([
		gitOk(repo, "rev-list", "--left-right", "--count", `${base}...${head}`),
		git(repo, "merge-tree", "--write-tree", "--no-messages", "--name-only", base, head),
		gitOk(repo, "rev-parse", `${base}^{tree}`),
	]);
	if (merge.code > 1) throw new Error(`git merge-tree ${base} ${head.slice(0, 9)}: ${merge.err || merge.out}`);
	const [behind, ahead] = counts.split(/\s+/).map(Number) as [number, number];
	const [tree, ...files] = merge.out.split("\n");
	const conflicts = merge.code === 1 ? files.filter(Boolean) : [];
	return { ahead, behind, conflicts, onMain: ahead === 0 ? "new" : merge.code === 0 && tree === mainTree ? "yes" : "no" };
}

/** Commits of `head` that no remote branch holds. */
export const unpushedCount = async (repo: string, head: string) => Number(await gitOk(repo, "rev-list", "--count", head, "--not", "--remotes"));

/** Bytes `du` counts under `path` (APFS clones count in full), or why not. */
export async function diskBytes(path: string, timeout = 8000): Promise<number | string> {
	const r = await sh(["du", "-sk", path], { timeout });
	const kb = Number.parseInt(r.out, 10);
	return r.code === 0 && Number.isFinite(kb) ? kb * 1024 : r.err || `du exit ${r.code}`;
}

export const gb = (bytes: number) => (bytes >= 1024 ** 3 ? `${(bytes / 1024 ** 3).toFixed(1)} GB` : `${Math.round(bytes / 1024 ** 2)} MB`);

type Env = Record<string, string | undefined>;

/** The agent session this command serves, as the guard names it (omp: the root of the `task` chain). */
export function sessionId(env: Env): string | undefined {
	if (env.PI_SESSION_ID) {
		const file = env.PI_SESSION_FILE;
		return rootSession({ getSessionId: () => env.PI_SESSION_ID, getHeader: () => (file ? sessionHeader(file) : undefined) });
	}
	return env.CLAUDE_CODE_SESSION_ID || env.CODEX_THREAD_ID || undefined;
}

/** An agent's shell, whether or not it says which session it is. */
export const isAgent = (env: Env) => Boolean(env.OMPCODE || env.CLAUDECODE || env.CODEX_SANDBOX || env.CODEX_THREAD_ID);

/** Who `wt:new` locks for when no agent is running it. The guard knows no such owner, so agents leave it alone. */
export const humanOwner = () => `human:${userInfo().username}`;

/** Is the lock this caller's: their session's, or their own as a person. */
export function mine(lock: string | undefined, env: Env): boolean {
	if (lock === undefined) return false;
	const session = sessionId(env);
	const owner = session ? `owner=session:${session}` : isAgent(env) ? undefined : humanOwner();
	return owner !== undefined && (lock === owner || lock.startsWith(`${owner} `));
}
