// The claims of skills/bun that need no network, run against the Bun this repo pins. A Bun bump that changes one fails
// here and names the line of the skill to fix.
import { afterAll, describe, expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

const SKILL = join(import.meta.dir, "../skills/bun");
const dir = mkdtempSync(join(tmpdir(), "bun-skill-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));

/** Where the skill says it, as the message of a failing expectation. */
function claim(file: string, words: string): string {
	const at = readFileSync(join(SKILL, file), "utf8").split("\n").findIndex((l) => l.includes(words));
	if (at < 0) throw new Error(`skills/bun/${file} no longer says "${words}": update this test with the skill`);
	return `skills/bun/${file}:${at + 1} no longer holds on Bun ${Bun.version}`;
}

/** A project of these files, and `bun` run inside it with a home of its own. */
function project(files: Record<string, string>) {
	const root = mkdtempSync(join(dir, "p-"));
	for (const [name, text] of Object.entries(files)) {
		mkdirSync(dirname(join(root, name)), { recursive: true });
		writeFileSync(join(root, name), text);
	}
	const home = join(root, "home");
	return (...args: string[]) => {
		const r = Bun.spawnSync([process.execPath, ...args], {
			cwd: root,
			env: { ...process.env, HOME: home, USERPROFILE: home, XDG_CONFIG_HOME: "", NODE_ENV: "" },
		});
		return { code: r.exitCode, out: r.stdout.toString(), err: r.stderr.toString() };
	};
}

const RUNS_ON = { "package.json": `{"scripts":{"on":"node -e \\"console.log(process.versions.bun ? 'bun' : 'node')\\""}}` };

describe.skipIf(!Bun.which("node"))("`[run] bun = true`", () => {
	test("in the home bunfig it does nothing for bun run", () => {
		const bun = project({ ...RUNS_ON, "home/.bunfig.toml": "[run]\nbun = true\n" });
		expect(bun("run", "--silent", "on").out.trim(), claim("SKILL.md", "does nothing for `bun run`")).toBe("node");
	});
	test("in the project's bunfig it runs the script's node as Bun", () => {
		const bun = project({ ...RUNS_ON, "bunfig.toml": "[run]\nbun = true\n" });
		expect(bun("run", "--silent", "on").out.trim(), claim("runtime.md", "or `[run] bun = true`")).toBe("bun");
	});
});

describe.skipIf(process.platform === "win32")("child processes", () => {
	const spawn = `const p = Bun.spawn(["sleep", "30"], { stdio: ["ignore", "ignore", "ignore"] }); await Bun.write("child.pid", String(p.pid)); p.unref(); process.exit(0);\n`;
	async function survives(files: Record<string, string>): Promise<boolean> {
		const bun = project({ "spawn.ts": spawn, "read.ts": `console.log(await Bun.file("child.pid").text());`, ...files });
		bun("run", "spawn.ts");
		const pid = Number(bun("read.ts").out);
		await Bun.sleep(300);
		try {
			process.kill(pid, "SIGKILL");
			return true;
		} catch {
			return false;
		}
	}
	test("outlive the parent, except with noOrphans in the project", async () => {
		const says = claim("runtime.md", "none did");
		expect(await survives({}), says).toBe(true);
		expect(await survives({ "bunfig.toml": "[run]\nnoOrphans = true\n" }), says).toBe(false);
	});
});

test("an un-awaited .rejects that should fail does fail the test", () => {
	const bun = project({ "a.test.ts": `import { expect, test } from "bun:test";\ntest("x", () => { expect(Promise.resolve(1)).rejects.toThrow(); });\n` });
	const r = bun("test", "./a.test.ts");
	expect(r.err, claim("test.md", "they return a promise")).toContain("1 fail");
});

test("Bun.serve is in production mode, also under NODE_ENV=development", () => {
	const serve = `const s = Bun.serve({ port: 0, fetch() { throw new Error("x"); } });\nconsole.log(s.development);\nawait s.stop(true);\n`;
	const bun = project({ "s.ts": serve, ".env.dev": "NODE_ENV=development\n" });
	const says = claim("runtime.md", "it runs in production mode");
	expect(bun("s.ts").out.trim(), says).toBe("false");
	expect(bun("--env-file=.env.dev", "s.ts").out.trim(), says).toBe("false");
	expect(bun("--hot", "-e", `const s = Bun.serve({ port: 0, fetch: () => new Response() }); console.log(s.development); process.exit(0);`).out.trim(), says).toBe("true");
});

test("a child ended by a signal has no exit status", () => {
	if (process.platform === "win32") return;
	const r = Bun.spawnSync(["sh", "-c", "kill -9 $$"]);
	expect(r.exitCode as number | null, claim("runtime.md", "has no exit status")).toBeNull();
});

test("an unknown install flag is an error", () => {
	const bun = project({ "package.json": "{}" });
	expect(bun("install", "--no-such-flag").code, claim("install.md", "an unknown flag is an error")).not.toBe(0);
});

// What the table of test.md says each mode leaves for the next file, one row each.
describe("isolation modes", () => {
	const files = {
		"state.ts": "export const seen: string[] = [];\n",
		"a.test.ts": `import fs from "node:fs";\nimport { test } from "bun:test";\nimport { seen } from "./state.ts";\ntest("a", () => { Reflect.set(globalThis, "leak", 1); Reflect.set(fs, "leak", 1); seen.push("a"); });\n`,
		"b.test.ts": `import fs from "node:fs";\nimport { test } from "bun:test";\nimport { seen } from "./state.ts";\ntest("b", () => console.log("LEFT", "leak" in globalThis, seen.length > 0, "leak" in fs));\n`,
	};
	// The expectation is the table's own cells: "leaks…" means the next file sees it.
	test.each<[string, string[]]>([
		["`bun test`", []],
		["`--isolate`", ["--isolate"]],
		["`--isolate=modules`", ["--isolate=modules"]],
		["`--parallel`", ["--parallel=2"]],
		// One worker: the row speaks of files in the same worker, and with two a busy machine may give each file its own.
		["`--parallel --no-isolate`", ["--parallel=1", "--no-isolate"]],
	])("%s", (row, flags) => {
		const line = readFileSync(join(SKILL, "test.md"), "utf8").split("\n").find((l) => l.startsWith(`| ${row} |`));
		const says = (line ?? "").split("|").slice(2, 5).map((cell) => cell.includes("leaks"));
		const r = project(files)("test", ...flags, "./a.test.ts", "./b.test.ts");
		// `--parallel` prints what a worker logs on stderr.
		const saw = /LEFT (.*)/.exec(r.out + r.err)?.[1]?.split(" ").map((x) => x === "true");
		expect(saw, claim("test.md", `| ${row} |`)).toEqual(says);
	});
});

// A registry on this machine, with one version published now: no network, and every age rule refuses it.
test.skipIf(process.platform === "win32")("bunx does not apply the project's minimumReleaseAge", async () => {
	const pkg = mkdtempSync(join(dir, "pkg-"));
	mkdirSync(join(pkg, "package"));
	writeFileSync(join(pkg, "package/package.json"), JSON.stringify({ name: "just-out", version: "1.0.0", bin: { "just-out": "cli.js" } }));
	writeFileSync(join(pkg, "package/cli.js"), `#!/usr/bin/env node\nconsole.log("ran");\n`, { mode: 0o755 });
	Bun.spawnSync(["tar", "-czf", "just-out.tgz", "package"], { cwd: pkg });
	using registry = Bun.serve({
		port: 0,
		fetch(req): Response {
			if (req.url.endsWith(".tgz")) return new Response(Bun.file(join(pkg, "just-out.tgz")));
			const now = new Date().toISOString();
			const version = { name: "just-out", version: "1.0.0", bin: { "just-out": "cli.js" }, dist: { tarball: `${registry.url}just-out.tgz` } };
			return Response.json({ name: "just-out", "dist-tags": { latest: "1.0.0" }, versions: { "1.0.0": version }, time: { "1.0.0": now } });
		},
	});
	const root = mkdtempSync(join(dir, "p-"));
	writeFileSync(join(root, "package.json"), "{}");
	writeFileSync(join(root, "bunfig.toml"), `[install]\nminimumReleaseAge = "3d"\n`);
	// The registry above answers in this process, so the child must not block it.
	const bun = async (...args: string[]) => {
		const env = { ...process.env, HOME: join(root, "home"), XDG_CONFIG_HOME: "", TMPDIR: mkdtempSync(join(root, "tmp-")), BUN_INSTALL_CACHE_DIR: join(root, "cache"), BUN_CONFIG_REGISTRY: registry.url.href };
		const p = Bun.spawn([process.execPath, ...args], { cwd: root, env, stdout: "pipe", stderr: "pipe" });
		return { code: await p.exited, out: await new Response(p.stdout).text(), err: await new Response(p.stderr).text() };
	};
	const says = claim("install.md", "`bunx` does not apply the project's setting");
	const add = await bun("add", "just-out");
	expect(add.err, says).toContain("minimum-release-age");
	const x = await bun("x", "just-out@1.0.0");
	expect(x.out, `${says}: ${x.err}`).toContain("ran");
});

test("`--changed` does not see what a .svelte file imports", () => {
	const plugin = `import { plugin } from "bun";\nplugin({ name: "s", setup(b) { b.onLoad({ filter: /\\.svelte$/ }, () => ({ contents: "", loader: "js" })); } });\n`;
	const bun = project({
		"leaf.ts": "export const v = 1;\n",
		"child.svelte": `<script lang="ts">\n  import { v } from "./leaf";\n</script>\n{v}\n`,
		"a.test.ts": `import "./child.svelte";\nimport { test } from "bun:test";\ntest("x", () => {});\n`,
		"preload.ts": plugin,
		"package.json": "{}",
	});
	const root = bun("-e", "console.log(process.cwd())").out.trim();
	const git = (...a: string[]) => Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", ...a], { cwd: root });
	git("init", "-q");
	git("add", "-A");
	git("commit", "-qm", "base");
	writeFileSync(join(root, "leaf.ts"), "export const v = 2;\n");
	const r = bun("test", "--preload", "./preload.ts", "--changed");
	expect(r.out + r.err, claim("test.md", "It does not read the imports inside a `.svelte` file")).toContain("no test files are affected");
});
