// The crate graph and the library list come from the real `cargo metadata`, and the planned commands run in a real
// (tiny) workspace: one library crate with a doctest and one bin-only crate, laid out as this repo's `crates/<name>/`.
// Incident: `cargo test -p <bin-only crate> --doc` fails with "no library targets found", and the planner emitted it for
// every change confined to atlas-desktop or atlas-cli.
import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHECKS } from "./map.ts";
import { localProof } from "./proof.ts";
import { type Planned, plan } from "./plan.ts";
import { argvOf, MIN_FREE_HEAVY, readProofs, readState, run, workspaceMeta } from "./run.ts";

const dir = mkdtempSync(join(tmpdir(), "checks-run-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const put = (f: string, text: string) => {
	mkdirSync(join(dir, f, ".."), { recursive: true });
	writeFileSync(join(dir, f), text);
};
put("Cargo.toml", '[workspace]\nresolver = "2"\nmembers = ["crates/*"]\n');
put("crates/libby/Cargo.toml", '[package]\nname = "libby"\nversion = "0.1.0"\nedition = "2021"\n');
put("crates/libby/src/lib.rs", "/// ```\n/// assert_eq!(libby::two(), 2);\n/// ```\npub fn two() -> u32 { 2 }\n");
put("crates/binny/Cargo.toml", '[package]\nname = "binny"\nversion = "0.1.0"\nedition = "2021"\n\n[dependencies]\nlibby = { path = "../libby" }\n');
put("crates/binny/src/main.rs", "fn main() { println!(\"{}\", libby::two()); }\n");
// A proc-macro-less third crate with both a lib and a bin: it has doctests too.
put("crates/both/Cargo.toml", '[package]\nname = "both"\nversion = "0.1.0"\nedition = "2021"\n');
put("crates/both/src/lib.rs", "pub fn one() -> u32 { 1 }\n");
put("crates/both/src/main.rs", "fn main() {}\n");

const cargo = (args: string[]) => {
	const r = Bun.spawnSync(["cargo", ...args], { cwd: dir, stdout: "pipe", stderr: "pipe", env: { ...process.env, CARGO_TARGET_DIR: join(dir, "target") } });
	return { code: r.exitCode, out: r.stdout.toString() + r.stderr.toString() };
};
const SLOW = 120_000;

describe("workspaceMeta reads the real cargo metadata", () => {
	test("the crate graph and which packages have a library target (a package with both a lib and a bin has one)", async () => {
		const m = await workspaceMeta(dir);
		expect(m.graph).toEqual({ libby: [], binny: ["libby"], both: [] });
		expect([...m.libs].sort()).toEqual(["both", "libby"]);
	}, SLOW);

	test("this repo: atlas-desktop and atlas-cli are bin-only, atlas-core is a library", async () => {
		const m = await workspaceMeta(join(import.meta.dir, "..", ".."));
		expect(m.libs).toContain("atlas-core");
		expect(m.libs).toContain("atlas-host");
		expect(m.libs).not.toContain("atlas-desktop");
		expect(m.libs).not.toContain("atlas-cli");
	}, SLOW);
});

describe("the planned doctests run where the old command failed", () => {
	test("cargo itself refuses --doc on a bin-only package (why the step must be skipped, not retried)", () => {
		const r = cargo(["test", "-p", "binny", "--doc"]);
		expect(r.code).not.toBe(0);
		expect(r.out).toContain("no library targets found");
	}, SLOW);

	test("a change in the bin-only crate plans no doctests; one in the library plans them and they pass", async () => {
		const m = await workspaceMeta(dir);
		const ofBin = plan(["crates/binny/src/main.rs"], m.graph, { libs: [...m.libs] });
		expect(ofBin.commands.map((c) => c.id)).not.toContain("doctests");
		const ofLib = plan(["crates/libby/src/lib.rs"], m.graph, { libs: [...m.libs] });
		const d = ofLib.commands.find((c) => c.id === "doctests")!;
		expect(d.cmd).toBe("cargo test -p libby --locked --doc --no-fail-fast"); // binny depends on libby but has no library
		// Every planned `cargo test` command succeeds in the real workspace (offline: no dependencies).
		for (const c of [...ofBin.commands, ...ofLib.commands].filter((x) => x.cmd.startsWith("cargo test"))) {
			const r = cargo(c.cmd.replace(/^cargo /, "").split(" ").filter((a) => a !== "--locked"));
			expect(r.code, `${c.cmd}\n${r.out}`).toBe(0);
		}
	}, SLOW);
});

// Incident (2026-12-16): the gate of several worktrees and agents ran at once, each with a cargo build and a 12-worker
// desktop suite, outside the heavy queue, and froze a 24 GB laptop. A heavy check queues on a dev machine; the marker
// rides along so the desktop suite inside it uses this slot instead of queueing again.
describe("a heavy check waits its turn in the machine-wide heavy queue", () => {
	const nextest = { id: "nextest", cmd: "cargo nextest run --workspace --locked", heavy: true };
	test("on a dev machine with atlas, the heavy check runs behind `atlas run --heavy`, marked as a heavy job", () => {
		expect(argvOf(nextest, "/bin/bash", {}, "/u/.atlas/bin/atlas")).toEqual([
			"/u/.atlas/bin/atlas", "run", "--heavy", "--label", "check:nextest", "--",
			"env", "ATLAS_HEAVY_JOB=1", "/bin/bash", "-c", "cargo nextest run --workspace --locked",
		]);
	});
	test("a light check, a GitHub Actions runner, a machine without atlas, and a gate already inside a heavy job run the command as is", () => {
		const plain = ["/bin/bash", "-c", nextest.cmd];
		expect(argvOf({ ...nextest, heavy: false }, "/bin/bash", {}, "/a")).toEqual(plain);
		expect(argvOf(nextest, "/bin/bash", { GITHUB_ACTIONS: "true" }, "/a")).toEqual(plain);
		// Coding agents set CI=true in their shells: they are the ones that must queue.
		expect(argvOf(nextest, "/bin/bash", { CI: "true" }, "/a")[0]).toBe("/a");
		expect(argvOf(nextest, "/bin/bash", {}, null)).toEqual(plain);
		expect(argvOf(nextest, "/bin/bash", { ATLAS_HEAVY_JOB: "1" }, "/a")).toEqual(plain);
	});
});

// Incident (2026-12-21): four full gates in a row were thrown away at their first flaky test, and a gate ran its 15
// checks one after another for 42 minutes. The commands here are real shell commands in a real throwaway git repo.
describe("the gate runs every check, at once where it can, and resumes on the same tree", () => {
	// A dev machine also when these tests run in CI, where --resume is off. ATLAS_HEAVY_JOB: already inside a heavy job, so a
	// test's heavy check does not wait in the machine's queue.
	const DEV = { ...process.env, ATLAS_HEAVY_JOB: "1", GITHUB_ACTIONS: undefined };
	/** A git repo with one commit, plus a directory outside it where the checks record that they ran. */
	const repo = () => {
		const root = mkdtempSync(join(dir, "gate-"));
		const cwd = join(root, "repo");
		const out = join(root, "out");
		mkdirSync(cwd);
		mkdirSync(out);
		writeFileSync(join(cwd, "tracked.txt"), "one\n");
		for (const a of [["init", "-q"], ["add", "-A"], ["-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "x", "--no-gpg-sign"]]) {
			expect(Bun.spawnSync(["git", ...a], { cwd }).exitCode).toBe(0);
		}
		/** A check that records one line per run and then does `then`. */
		const check = (id: string, then = "true", heavy = false): Planned => ({ id, area: "scripts", cmd: `echo . >> "${out}/${id}"; ${then}`, why: [], ...(heavy ? { heavy } : {}) });
		const runs = (id: string) => (existsSync(join(out, id)) ? readFileSync(join(out, id), "utf8").trim().split("\n").length : 0);
		const gate = (cmds: Planned[], o: { resume?: boolean; only?: string[]; free?: () => number } = {}) => run(cmds, { cwd, gate: "bun run check", env: DEV, free: () => MIN_FREE_HEAVY, ...o });
		return { cwd, out, check, runs, gate };
	};

	test("a failing check stops no other, in either lane, and the report names each failure and how to rerun only it", async () => {
		const r = repo();
		const report = await r.gate([r.check("light-bad", "exit 1"), r.check("heavy-bad", "exit 3", true), r.check("light-ok"), r.check("heavy-ok", "true", true)]);
		expect(["light-bad", "heavy-bad", "light-ok", "heavy-ok"].map(r.runs)).toEqual([1, 1, 1, 1]);
		expect(report.code).toBe(1);
		expect(report.results.filter((x) => x.status === "failed").map((x) => [x.id, x.exit, x.rerun])).toEqual([
			["light-bad", 1, "bun run check --only light-bad"],
			["heavy-bad", 3, "bun run check --only heavy-bad"],
		]);
	});

	// Incident (2027-01-01): a gate on a disk with 234 MB left ended in "linking with `cc` failed", which names no disk.
	test("with too little disk for a build nothing runs and the gate fails, but light checks alone still run", async () => {
		const r = repo();
		const free = () => MIN_FREE_HEAVY - 1;
		const refused = await r.gate([r.check("light"), r.check("heavy", "true", true)], { free });
		expect([refused.code, refused.results.length, r.runs("light"), r.runs("heavy")]).toEqual([1, 0, 0, 0]);
		const light = await r.gate([r.check("light"), r.check("heavy", "true", true)], { free, only: ["light"] });
		expect([light.code, r.runs("light"), r.runs("heavy")]).toEqual([0, 1, 0]);
	});

	test("light checks run while a heavy one does", async () => {
		const r = repo();
		// The heavy check, first in the plan, only passes once the light one has run.
		const wait = `for i in $(seq 100); do [ -f "${r.out}/light" ] && exit 0; sleep 0.1; done; exit 1`;
		const report = await r.gate([r.check("heavy", wait, true), r.check("light")]);
		expect(report.code).toBe(0);
	}, 30_000);

	test("a plain rerun runs everything; --resume repeats only what did not pass on this tree, and the report says so", async () => {
		const r = repo();
		const cmds = [r.check("good"), r.check("bad", "exit 1")];
		await r.gate(cmds);
		const plain = await r.gate(cmds);
		expect([r.runs("good"), r.runs("bad")]).toEqual([2, 2]);
		expect(plain.resume).toBe(false);

		const resumed = await r.gate(cmds, { resume: true });
		expect([r.runs("good"), r.runs("bad")]).toEqual([2, 3]);
		expect(resumed.resume).toBe(true);
		expect(resumed.results.map((x) => x.status)).toEqual(["resumed", "failed"]);

		writeFileSync(join(r.cwd, "untracked.txt"), "new\n");
		await r.gate(cmds, { resume: true });
		expect(r.runs("good")).toBe(3);

		// Another command under the same id is another check.
		await r.gate([{ ...cmds[0]!, cmd: `${cmds[0]!.cmd}; true` }], { resume: true });
		expect(r.runs("good")).toBe(4);
	}, 30_000);

	test("a check that reads the network or the clock is never resumed, and any pass expires after 24 h", async () => {
		const r = repo();
		const cmds = [r.check("stable"), { ...r.check("advisories"), volatile: true }];
		await r.gate(cmds);
		await r.gate(cmds, { resume: true });
		expect([r.runs("stable"), r.runs("advisories")]).toEqual([1, 2]);

		// Age the recorded proofs by 25 h.
		for (const p of readProofs(r.cwd)) writeFileSync(p.file, JSON.stringify({ ...p, at: new Date(Date.now() - 25 * 3600_000).toISOString() }));
		await r.gate(cmds, { resume: true });
		expect(r.runs("stable")).toBe(2);
	});

	// 2026-12-23: 12 worktrees, and a check proved in one ran again in the next with the same bytes.
	test("a pass proved in one worktree is resumed in another with the same bytes, saying who proved it and when; other bytes run", async () => {
		const r = repo();
		const other = join(r.cwd, "..", "other");
		expect(Bun.spawnSync(["git", "worktree", "add", "-q", "-b", "two", other], { cwd: r.cwd }).exitCode).toBe(0);
		const cmds = [r.check("good")];
		const first = await r.gate(cmds);
		const there = await run(cmds, { cwd: other, gate: "bun run check", resume: true, env: DEV });
		expect(r.runs("good")).toBe(1);
		// As git names it: on Windows the temp directory comes with a short name (RUNNER~1) that git spells out.
		const top = Bun.spawnSync(["git", "rev-parse", "--show-toplevel"], { cwd: r.cwd }).stdout.toString().trim();
		expect(there.results[0]).toMatchObject({ status: "resumed", provedBy: { by: top } });
		expect(Date.parse(there.results[0]!.provedBy!.at)).toBeGreaterThan(Date.now() - 60_000);
		expect(first.results[0]!.status).toBe("passed");
		// The other worktree's own report is its own: it did not take over the first one's.
		expect(readState(r.cwd).last!.results[0]!.status).toBe("passed");

		writeFileSync(join(other, "tracked.txt"), "two\n");
		await run(cmds, { cwd: other, gate: "bun run check", resume: true, env: DEV });
		expect(r.runs("good")).toBe(2);
	});

	// Incident (2026-12-29): git stores file times in whole seconds and re-reads a file as new as its index. The scratch
	// index was a copy with a time of its own, so an edit of the same size in the second of a checkout kept the old proof.
	test("an edit of the same size, in the second git last wrote its index, is other bytes", async () => {
		const r = repo();
		const cmds = [r.check("good")];
		await r.gate(cmds);
		// One past second for the checkout, the index and the edit. No test can set a ctime, so git is told to ignore it.
		const file = join(r.cwd, "tracked.txt");
		const second = Math.floor(Date.now() / 1000) - 60;
		utimesSync(file, second, second);
		for (const a of [["config", "core.trustctime", "false"], ["add", "-A"]]) expect(Bun.spawnSync(["git", ...a], { cwd: r.cwd }).exitCode).toBe(0);
		utimesSync(join(r.cwd, ".git/index"), second, second);
		writeFileSync(file, "two\n");
		utimesSync(file, second, second);
		await r.gate(cmds, { resume: true });
		expect(r.runs("good")).toBe(2);
	});

	test("a GitHub Actions runner never resumes a proof, whatever it was asked", async () => {
		const r = repo();
		const cmds = [r.check("good")];
		await r.gate(cmds);
		await run(cmds, { cwd: r.cwd, gate: "bun run check", resume: true, env: { ...DEV, GITHUB_ACTIONS: "true" } });
		expect(r.runs("good")).toBe(2);
	});

	test("the volatile checks of the map are the ones that read the network", () => {
		expect(plan(undefined).commands.filter((c) => c.volatile).map((c) => c.id)).toEqual(["deny", "site-build"]);
	});

	test("a heavy check that writes into the source tree starts only after the light scanners of it are done", async () => {
		const r = repo();
		const scan = { ...r.check("scan", `sleep 0.5; touch "${r.out}/scanned"`), tree: true };
		const write = { ...r.check("write", `[ -f "${r.out}/scanned" ]`, true), tree: true };
		// Neither order in the plan lets them overlap.
		const report = await r.gate([write, r.check("other"), scan]);
		expect(report.code).toBe(0);
		expect(plan(undefined).commands.filter((c) => c.tree).map((c) => c.id)).toEqual(["desktop", "i18n", "mobile", "scripts", "scripts-types", "dup", "unused", "rules", "site-check", "site-build"]);
	}, 30_000);

	test("a check during which the tree changed is not recorded as passed", async () => {
		const r = repo();
		const cmds = [r.check("writes", "date +%s%N >> tracked.txt")];
		await r.gate(cmds);
		await r.gate(cmds, { resume: true });
		expect(r.runs("writes")).toBe(2);
	});

	test("--only runs exactly the named checks, again even if they passed; an unknown name is an error", async () => {
		const r = repo();
		const cmds = [r.check("a"), r.check("b")];
		await r.gate(cmds);
		await r.gate(cmds, { only: ["b"] });
		expect([r.runs("a"), r.runs("b")]).toEqual([1, 2]);
		await expect(r.gate(cmds, { only: ["nope"] })).rejects.toThrow("nope");
	});

	test("no check was dropped: the full gate is these 18, and the runner runs each of them", async () => {
		const all = ["fmt", "lockfile", "changelog", "clippy", "nextest", "doctests", "hostd-faults", "deny", "skills", "workflows", "desktop", "i18n", "mobile", "relay", "scripts", "scripts-types", "dup", "unused", "rules", "site-check", "site-build"];
		expect(CHECKS.filter((k) => k.cmd).map((k) => k.id)).toEqual(all);
		const r = repo();
		const planned = plan(undefined).commands;
		await r.gate(planned.map((c) => ({ ...r.check(c.id), heavy: c.heavy })));
		expect(all.map(r.runs)).toEqual(all.map(() => 1));
	});

	test("one flaky test does not end the Rust suite: the gate's cargo test commands keep going", () => {
		const cmds = Object.fromEntries(plan(undefined).commands.map((c) => [c.id, c.cmd]));
		expect(cmds.nextest).toContain("--no-fail-fast");
		expect(cmds.doctests).toContain("--no-fail-fast");
	});
});

// The proof pr:merge and an alpha release rely on while CI is off (proof.ts): only a whole run on the very bytes.
describe("the local proof of a tree", () => {
	const repo = mkdtempSync(join(tmpdir(), "checks-proof-"));
	afterAll(() => rmSync(repo, { recursive: true, force: true }));
	const git = (...args: string[]) => {
		const r = Bun.spawnSync(["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], { cwd: repo });
		if (r.exitCode !== 0) throw new Error(r.stderr.toString());
		return r.stdout.toString().trim();
	};
	git("init", "-q");
	const commit = (text: string) => {
		writeFileSync(join(repo, "a.txt"), text);
		git("add", "-A");
		git("commit", "-q", "-m", text);
		return git("rev-parse", "HEAD");
	};
	const main = commit("main");
	const first = commit("first of the branch");
	const head = commit("head");
	const tree = () => git("rev-parse", "HEAD^{tree}");
	const ok: Planned = { id: "ok", area: "rules", cmd: "true", why: [] };
	const bad: Planned = { ...ok, id: "bad", cmd: "test ! -e broken" };
	const gate = (base: string | null, only?: string[]) => run([ok, bad], { cwd: repo, gate: "bun run check:changed", env: { GITHUB_ACTIONS: "true" }, proves: { base }, only });
	const proof = () => localProof(repo, tree(), main);

	test("a whole run that passed proves it; --only and a failed run of other bytes do not change that", async () => {
		await gate(main, ["ok"]);
		expect(proof()).toBeUndefined();
		await gate(main);
		expect(proof()).toContain("bun run check:changed");
		writeFileSync(join(repo, "broken"), "");
		await gate(main);
		rmSync(join(repo, "broken"));
		expect(proof()).toBeDefined();
	});

	test("bytes that are not the committed ones prove nothing about the commit", async () => {
		const committed = tree();
		rmSync(join(repo, ".git", "atlas-proofs"), { recursive: true, force: true });
		writeFileSync(join(repo, "a.txt"), "edited, not committed");
		await gate(main);
		git("checkout", "-q", "a.txt");
		expect(localProof(repo, committed, main)).toBeUndefined();
	});

	test("a run against a base the target does not have (a narrower --base) left commits unchecked", async () => {
		await gate(first);
		expect(proof()).toBeUndefined();
		expect(localProof(repo, tree(), head)).toBeDefined();
	});
});
