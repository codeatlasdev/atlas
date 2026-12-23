// The formatting of the files a push sends, judged before it leaves (scripts/git-hooks/pre-push): a CI round lost to
// prettier costs half an hour, this costs a second. Refs on stdin, one `<local ref> <local sha> <remote ref>
// <remote sha>` per line (githooks(5)). Exit 1 with the command that fixes it. The pushed commit is read, not the
// working tree, so a fix left uncommitted does not pass here and fail in CI.
import { existsSync } from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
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

/** `path` -> its text in the pushed commit, for every file the push adds or changes. */
function pushed(stdin: string): Map<string, string> {
	const files = new Map<string, string>();
	for (const { localSha, remoteSha } of parsePushLines(stdin)) {
		if (none(localSha)) continue;
		const known = !none(remoteSha) && git("cat-file", "-e", `${remoteSha}^{commit}`) !== undefined;
		const base = known ? remoteSha : git("merge-base", "origin/main", localSha)?.trim();
		if (!base) continue;
		const names = git("diff", "--name-only", "-z", "--diff-filter=d", base, localSha, "--", "apps/desktop/src", "*.rs");
		const paths = names?.split("\0").filter(Boolean) ?? [];
		texts(localSha, paths).forEach((text, i) => files.set(paths[i], text));
	}
	return files;
}

async function prettierProblems(files: [string, string][]): Promise<string[]> {
	if (!files.length) return [];
	if (!existsSync(join(DESKTOP, "node_modules/prettier"))) {
		console.error("format: apps/desktop has no node_modules, prettier not checked (cd apps/desktop && bun install)");
		return [];
	}
	const prettier: typeof import("prettier") = createRequire(join(DESKTOP, "package.json"))("prettier");
	process.chdir(DESKTOP); // prettier finds the plugins its config names from the working directory
	const bad: string[] = [];
	for (const [path, text] of files) {
		const filepath = join(DESKTOP, path.slice("apps/desktop/".length));
		const info = await prettier.getFileInfo(filepath, { ignorePath: join(DESKTOP, ".prettierignore") });
		if (info.ignored || !info.inferredParser) continue;
		const options = await prettier.resolveConfig(filepath, { editorconfig: true });
		// A file prettier cannot parse is for the type check to report, with a better message.
		const ok = await prettier.check(text, { ...options, filepath }).catch(() => true);
		if (!ok) bad.push(path.slice("apps/desktop/".length));
	}
	return bad;
}

async function rustProblems(files: [string, string][]): Promise<string[]> {
	const bad: string[] = [];
	const queue = [...files];
	const worker = async () => {
		for (let next = queue.shift(); next; next = queue.shift()) {
			const [path, text] = next;
			const p = Bun.spawn(["rustfmt", "--edition", "2024", "--emit", "stdout"], { stdin: Buffer.from(text), stderr: "ignore" });
			const [out, code] = await Promise.all([new Response(p.stdout).text(), p.exited]);
			if (code === 0 && out !== text) bad.push(path);
		}
	};
	await Promise.all(Array.from({ length: 4 }, worker));
	return bad.sort();
}

const files = [...pushed(await Bun.stdin.text())];
const [web, rust] = await Promise.all([
	prettierProblems(files.filter(([p]) => p.startsWith("apps/desktop/src/"))),
	rustProblems(files.filter(([p]) => p.endsWith(".rs"))),
]);
if (web.length) console.error(`refused: ${web.length} file(s) in this push are not formatted, and CI would fail on them. Fix, commit, push again:\n  cd apps/desktop && bunx prettier --write ${web.join(" ")}`);
if (rust.length) console.error(`refused: ${rust.length} Rust file(s) in this push are not formatted (${rust.join(", ")}), and CI would fail on them. Fix, commit, push again:\n  cargo fmt --all`);
process.exit(web.length + rust.length ? 1 : 0);
