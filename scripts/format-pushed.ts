// The formatting of the files a push sends, judged before it leaves (scripts/git-hooks/pre-push): a CI round lost to
// formatting costs half an hour, this costs a second. Refs on stdin, one `<local ref> <local sha> <remote ref>
// <remote sha>` per line (githooks(5)). Exit 1 with the command that fixes it. The pushed commit is read, not the
// working tree, so a fix left uncommitted does not pass here and fail in CI.
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { parsePushLines } from "./lib/agent-guard/prepush";

const DESKTOP = resolve(import.meta.dir, "../apps/desktop");
const none = (sha: string) => /^0+$/.test(sha);

function git(...args: string[]): string | undefined {
	const r = Bun.spawnSync(["git", ...args], { stderr: "ignore" });
	return r.exitCode === 0 ? r.stdout.toString() : undefined;
}

/** The text of each `path` at `sha`, read by one git process. */
function texts(sha: string, paths: string[]): string[] {
	const r = Bun.spawnSync(["git", "cat-file", "--batch"], { stdin: Buffer.from(paths.map((p) => `${sha}:${p}\n`).join("")) });
	const out: string[] = [];
	let at = 0;
	for (const path of paths) {
		const eol = r.stdout.indexOf(10, at);
		const size = Number(r.stdout.subarray(at, eol).toString().split(" ")[2]); // `<oid> blob <size>`
		if (eol < 0 || !Number.isInteger(size)) throw new Error(`git cat-file gave no text for ${path}`);
		out.push(r.stdout.subarray(eol + 1, eol + 1 + size).toString());
		at = eol + 1 + size + 1;
	}
	return out;
}

/** `path` -> its text in the pushed commit, for every file the push adds or changes that `cargo fmt --all` or `bun fmt` reaches in CI. */
function pushed(stdin: string): Map<string, string> {
	const files = new Map<string, string>();
	for (const { localSha, remoteSha } of parsePushLines(stdin)) {
		if (none(localSha)) continue;
		const known = !none(remoteSha) && git("cat-file", "-e", `${remoteSha}^{commit}`) !== undefined;
		const base = known ? remoteSha : git("merge-base", "origin/main", localSha)?.trim();
		if (!base) continue;
		const names = git("diff", "--name-only", "-z", "--diff-filter=d", base, localSha, "--", "apps/desktop/src", "crates/*.rs");
		if (names === undefined) throw new Error(`git diff failed: cannot tell which files ${localSha} sends`);
		const paths = names.split("\0").filter(Boolean);
		texts(localSha, paths).forEach((text, i) => files.set(paths[i], text));
	}
	return files;
}

/** The files of apps/desktop, relative to it, that `bun fmt` would change: one run over a copy beside the desktop's config. */
function webProblems(files: [string, string][]): string[] {
	if (!files.length) return [];
	const dir = mkdtempSync(join(tmpdir(), "format-pushed-"));
	try {
		copyFileSync(join(DESKTOP, "bunfig.toml"), join(dir, "bunfig.toml"));
		for (const [path, text] of files) {
			const to = join(dir, path.slice("apps/desktop/".length));
			mkdirSync(dirname(to), { recursive: true });
			writeFileSync(to, text);
		}
		const r = Bun.spawnSync([process.execPath, "fmt", "--no-script", "--list-different", "src"], { cwd: dir, stderr: "pipe" });
		// Exit 2 also means a file that does not parse: the type check reports it, with a better message.
		const bad = r.stdout.toString().split("\n").filter((l) => l.startsWith("src/"));
		if (r.exitCode === null) throw new Error(`bun fmt was killed by ${r.signalCode}`);
		if (r.exitCode === 1 && !bad.length) throw new Error(`bun fmt said nothing it would change: ${r.stderr}`);
		return bad;
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

async function rustProblems(files: [string, string][]): Promise<string[]> {
	const bad: string[] = [];
	const queue = [...files];
	const worker = async () => {
		for (let next = queue.shift(); next; next = queue.shift()) {
			const [path, text] = next;
			const p = Bun.spawn(["rustfmt", "--edition", "2024", "--emit", "stdout"], { stdin: Buffer.from(text), stderr: "ignore" });
			const [out, code] = await Promise.all([new Response(p.stdout).text(), p.exited]);
			if (p.signalCode) throw new Error(`rustfmt was killed by ${p.signalCode} on ${path}`);
			if (code === 0 && out !== text) bad.push(path);
		}
	};
	await Promise.all(Array.from({ length: 4 }, worker));
	return bad.sort();
}

const files = [...pushed(await Bun.stdin.text())];
const web = webProblems(files.filter(([p]) => p.startsWith("apps/desktop/src/")));
const rust = await rustProblems(files.filter(([p]) => p.endsWith(".rs")));
if (web.length) console.error(`refused: ${web.length} file(s) in this push are not formatted, and CI would fail on them. Fix, commit, push again:\n  cd apps/desktop && bun fmt ${web.join(" ")}`);
if (rust.length) console.error(`refused: ${rust.length} Rust file(s) in this push are not formatted (${rust.join(", ")}), and CI would fail on them. Fix, commit, push again:\n  cargo fmt --all`);
process.exit(web.length + rust.length ? 1 : 0);
