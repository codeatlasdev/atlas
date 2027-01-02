// The daily release (scripts/daily-release.ts) on real git repositories: a bare `origin`, a checkout of main, the real
// cargo and git, and a `gh` that keeps releases, runs and issues in a JSON file and creates the tag on publish, as GitHub does.
import { beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join } from "node:path";

setDefaultTimeout(60_000);
/** A copy of the scripts beside a release-keys.json with no key: publishing signs through them, never with this repository's. */
let script = "";

const FAKE_GH = `#!/usr/bin/env bun
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
const path = process.env.FAKE_STATE;
const s = JSON.parse(readFileSync(path, "utf8"));
const a = process.argv.slice(2);
const save = () => writeFileSync(path, JSON.stringify(s));
const opt = (n) => (a.indexOf(n) < 0 ? undefined : a[a.indexOf(n) + 1]);
const out = (v) => console.log(typeof v === "string" ? v : JSON.stringify(v));
const git = (...x) => Bun.spawnSync(["git", "--git-dir", s.origin, ...x]).stdout.toString().trim();
const sha256 = (t) => createHash("sha256").update(t).digest("hex");
const byTag = (t) => s.releases.find((r) => r.tag_name === t);
s.calls.push(a.join(" "));
save();
if (a[0] === "api") {
  const del = a.includes("DELETE");
  const url = a.find((x) => x.startsWith("repos/"));
  if (del && url.includes("/releases/")) s.releases = s.releases.filter((r) => String(r.id) !== url.split("/").at(-1));
  else if (del) git("update-ref", "-d", url.split("/git/")[1]);
  else if (url.includes("matching-refs/")) out(git("for-each-ref", "--format=%(refname)", "refs/" + url.split("matching-refs/")[1]).split("\\n").filter(Boolean).map((ref) => ({ ref })));
  else if (url.includes("/releases/latest")) out(byTag(s.latest) ?? {});
  else if (url.includes("/releases")) out(s.releases.map((r) => ({ ...r, assets: Object.entries(r.files).map(([name, text]) => ({ name, digest: "sha256:" + sha256(text) })) })));
  else if (url.includes("ci.yml/runs")) {
    const q = new URL("x:/" + url).searchParams;
    out({ workflow_runs: s.ci.filter((r) => (!q.get("head_sha") || r.head_sha === q.get("head_sha")) && (!q.get("branch") || r.head_branch === q.get("branch"))) });
  } else if (url.includes("release.yml/runs")) out({ workflow_runs: s.building });
  save();
} else if (a[0] === "release") {
  const r = byTag(a[2]);
  if (!r) { console.error("release not found"); process.exit(1); }
  if (a[1] === "view") {
    const q = opt("-q");
    out(q === ".isDraft" ? String(r.draft) : q === ".assets[].name" ? Object.keys(r.files).join("\\n") : { isDraft: r.draft });
  } else if (a[1] === "download") opt("-O") === "-" ? process.stdout.write(r.files[opt("-p")]) : writeFileSync(opt("-D") + "/" + opt("-p"), r.files[opt("-p")]);
  else if (a[1] === "edit") {
    if (a.includes("--draft=false")) { r.draft = false; git("update-ref", "refs/tags/" + r.tag_name, r.target_commitish); }
    if (a.some((x) => x === "--latest" || x === "--latest=true")) s.latest = r.tag_name;
    save();
  }
} else if (a[0] === "issue") {
  if (a[1] === "list") out(s.issues);
  else if (a[1] === "create") s.issues.push({ number: s.issues.length + 1, title: opt("--title"), body: opt("--body"), state: "OPEN", comments: 0 });
  else {
    const i = s.issues.find((x) => String(x.number) === a[2]);
    if (a[1] === "edit") i.body = opt("--body");
    if (a[1] === "comment") i.comments++;
    if (a[1] === "close") i.state = "CLOSED";
  }
  save();
} else if (a[0] === "attestation") {
  const text = readFileSync(a[2], "utf8");
  const r = s.releases.find((x) => x.files["manifest.json"] === text);
  out([{ verificationResult: { statement: { subject: r.attested } } }]);
} else if (a[0] === "pr") {
  if (a[1] === "create") { s.prs.push(opt("--head")); out("https://example.test/pr/" + s.prs.length); save(); }
}
`;

interface State {
	origin: string;
	releases: { id: number; tag_name: string; draft: boolean; target_commitish: string; files: Record<string, string>; attested: { name: string; digest: { sha256: string } }[] }[];
	ci: { head_sha: string; head_branch: string; status: string; conclusion: string; display_title: string }[];
	building: { status: string; display_title: string }[];
	issues: { number: number; title: string; body: string; state: string; comments: number }[];
	prs: string[];
	latest: string;
	calls: string[];
}

/** The fields of the script's --json the tests read. */
interface Result {
	action?: string;
	version: string;
	base?: string;
	commit: string;
	branch: string;
	checks: { id: string; ok: boolean; detail: string }[];
}

let bin = "";
beforeAll(() => {
	bin = mkdtempSync(join(tmpdir(), "daily-gh-"));
	writeFileSync(join(bin, "gh.ts"), FAKE_GH);
	// release-sign.sh calls `gh` from PATH.
	writeFileSync(join(bin, "gh"), FAKE_GH);
	chmodSync(join(bin, "gh"), 0o755);
	const tool = join(bin, "tool");
	cpSync(import.meta.dir, join(tool, "scripts"), { recursive: true, filter: (src) => !src.endsWith("node_modules") });
	cpSync(join(import.meta.dir, "../crates/atlas-core/data"), join(tool, "crates/atlas-core/data"), { recursive: true });
	writeFileSync(join(tool, "crates/atlas-core/data/release-keys.json"), JSON.stringify({ signed_since: null, keys: [] }));
	script = join(tool, "scripts/daily-release.ts");
});

function world() {
	const dir = mkdtempSync(join(tmpdir(), "daily-"));
	const origin = join(dir, "origin.git");
	const root = join(dir, "main");
	const statePath = join(dir, "state.json");
	const env: Record<string, string> = {
		...(process.env as Record<string, string>),
		PATH: `${bin}${delimiter}${process.env.PATH}`,
		GH: join(bin, "gh.ts"),
		FAKE_STATE: statePath,
		GIT_CONFIG_GLOBAL: join(dir, "gitconfig"),
		CLOUDFLARE_API_TOKEN: "",
		CLOUDFLARE_ACCOUNT_ID: "",
	};
	delete env.GITHUB_REPOSITORY;
	writeFileSync(env.GIT_CONFIG_GLOBAL, "[user]\n\tname = T\n\temail = t@example.com\n[init]\n\tdefaultBranch = main\n");
	const sh = (cwd: string, ...cmd: string[]) => {
		const r = Bun.spawnSync(cmd, { cwd, env, stdout: "pipe", stderr: "pipe" });
		if (r.exitCode !== 0) throw new Error(`${cmd.join(" ")}: ${r.stderr}`);
		return r.stdout.toString().trim();
	};
	const git = (...a: string[]) => sh(root, "git", ...a);
	const write = (file: string, text: string) => {
		mkdirSync(dirname(join(root, file)), { recursive: true });
		writeFileSync(join(root, file), text);
	};
	const state = (): State => JSON.parse(readFileSync(statePath, "utf8"));
	const set = (change: (s: State) => void) => {
		const s = state();
		change(s);
		writeFileSync(statePath, JSON.stringify(s));
	};
	const green = (sha: string, conclusion = "success", branch = "main") => set((s) => s.ci.unshift({ head_sha: sha, head_branch: branch, status: "completed", conclusion, display_title: "CI" }));
	const commit = (message: string) => {
		git("add", "-A");
		git("commit", "-qm", message);
		git("push", "-q", "origin", "HEAD:main");
		const sha = git("rev-parse", "HEAD");
		green(sha);
		return sha;
	};
	const note = (slug: string, areas = "desktop", section = "Added") => {
		write(`changes/${slug}.md`, `---\nsection: ${section}\nareas: ${areas}\n---\n**The ${slug} thing.** It works.\n`);
		return commit(`feat: ${slug}`);
	};
	const run = (...args: string[]) => {
		const r = Bun.spawnSync([process.execPath, script, ...args, "--root", root, "--json"], { cwd: root, env, stdout: "pipe", stderr: "pipe" });
		const text = r.stdout.toString().trim();
		let json: Result;
		try {
			json = JSON.parse(text.split("\n").at(-1) ?? "");
		} catch {
			throw new Error(`exit ${r.exitCode}: ${text}\n${r.stderr}`);
		}
		return { code: r.exitCode, json, stderr: r.stderr.toString() };
	};

	writeFileSync(statePath, JSON.stringify({ origin, releases: [], ci: [], building: [], issues: [], prs: [], latest: "v1.0.0-alpha.1", calls: [] } satisfies State));
	sh(dir, "git", "init", "-q", "--bare", origin);
	sh(dir, "git", "clone", "-q", origin, root);
	write("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\nresolver = "2"\n');
	write("crates/atlas-cli/Cargo.toml", '[package]\nname = "atlas-cli"\nversion = "1.0.0-alpha.1"\nedition = "2021"\n');
	write("crates/atlas-cli/src/lib.rs", "");
	write("CHANGELOG.md", "# Changelog\n\n## [Unreleased]\n\n## [1.0.0-alpha.1] - 2026-01-01\n\n- **First.** Hello.\n");
	write("data/yanked.json", '{\n  "yanked": []\n}\n');
	write(".gitignore", "target\n");
	sh(root, "cargo", "generate-lockfile", "--offline", "-q");
	commit("chore: start");
	git("tag", "v1.0.0-alpha.1");
	git("push", "-q", "origin", "v1.0.0-alpha.1");
	set((s) => s.releases.push({ id: 1, tag_name: "v1.0.0-alpha.1", draft: false, target_commitish: "main", files: {}, attested: [] }));

	const remote = (ref: string) => git("ls-remote", "origin", ref).split("\t")[0];
	const show = (rev: string, file: string) => git("show", `${rev}:${file}`);
	/** What release.yml's publish job leaves: a draft of the dispatched commit with its manifest and SHA256SUMS. */
	const draft = (version: string, sha: string, manifestCommit = sha) => {
		const manifest = JSON.stringify({ version, commit: manifestCommit });
		const hash = new Bun.CryptoHasher("sha256").update(manifest).digest("hex");
		set((s) => s.releases.unshift({ id: s.releases.length + 1, tag_name: `v${version}`, draft: true, target_commitish: sha, files: { "manifest.json": manifest, SHA256SUMS: `${hash}  manifest.json\n` }, attested: [{ name: "manifest.json", digest: { sha256: hash } }] }));
		green(sha, "success", "release-candidate");
	};
	return { dir, root, env, git, write, commit, note, run, state, set, green, remote, show, draft };
}

describe("plan", () => {
	test("skips until main has a change a person would notice", () => {
		const w = world();
		expect(w.run("plan").json).toMatchObject({ action: "skip", code: "nothing-new" });
		w.note("lint-fix", "contributors");
		expect(w.run("plan").json).toMatchObject({ action: "skip", code: "nothing-new" });
		const base = w.note("tabs");
		expect(w.run("plan").json).toMatchObject({ action: "prepare", version: "1.0.0-alpha.2", base });
	});

	test("skips while main is red, and ignores a cancelled run in front of the red one", () => {
		const w = world();
		const sha = w.note("tabs");
		w.green(sha, "failure");
		w.green(sha, "cancelled");
		expect(w.run("plan").json).toMatchObject({ action: "skip", code: "main-red" });
	});
});

describe("while CI is off", () => {
	const off = { head_branch: "main", status: "completed", conclusion: "success", display_title: "CI [off, nothing tested] main", event: "push" };

	// Incident (1.5.0-alpha.35): a red run from before CI was turned off held the release, and the way out was hours of CI.
	test("an old red run holds nothing back, and the candidate starts no CI", () => {
		const w = world();
		const sha = w.note("tabs");
		w.green(sha, "failure");
		w.set((s) => s.ci.unshift({ ...off, head_sha: sha }));
		const r = w.run("prepare");
		expect(r.json).toMatchObject({ action: "prepare", version: "1.0.0-alpha.2" });
		const started = w.state().calls.filter((c) => c.startsWith("workflow run"));
		expect(started.map((c) => c.split(" ")[2])).toEqual(["release.yml"]);
	});
});

describe("prepare", () => {
	test("builds the release commit off main, without a tag or a push to main, and a rerun reuses it", () => {
		const w = world();
		const base = w.note("tabs");
		const first = w.run("prepare").json;
		expect(first).toMatchObject({ action: "prepare", version: "1.0.0-alpha.2", base });
		expect(w.remote("refs/heads/main")).toBe(base);
		expect(w.remote("refs/tags/v1.0.0-alpha.2")).toBe("");
		expect(w.remote(`refs/heads/${first.branch}`)).toBe(first.commit);
		expect(w.git("rev-parse", `${first.commit}^`)).toBe(base);
		expect(w.show(first.commit, "crates/atlas-cli/Cargo.toml")).toContain('version = "1.0.0-alpha.2"');
		expect(w.show(first.commit, "Cargo.lock")).toContain('version = "1.0.0-alpha.2"');
		expect(w.show(first.commit, "CHANGELOG.md")).toContain("**The tabs thing.**");
		expect(w.git("ls-tree", "--name-only", first.commit, "changes/")).toBe("");
		expect(w.state().calls).toContain(`workflow run release.yml --repo codeatlasdev/atlas --ref main -f tag=v1.0.0-alpha.2 -f commit=${first.commit}`);
		expect(w.run("prepare").json.commit).toBe(first.commit);
	});

	test("--dry-run writes and dispatches nothing", () => {
		const w = world();
		w.note("tabs");
		expect(w.run("prepare", "--dry-run").json).toMatchObject({ action: "prepare", dryRun: true });
		expect(w.git("ls-remote", "--heads", "origin").split("\n")).toHaveLength(1);
		expect(w.state().calls.filter((c) => c.startsWith("workflow"))).toEqual([]);
	});

	test("a waiting draft is left alone until main has something new, then replaced under the same version", () => {
		const w = world();
		w.note("tabs");
		const first = w.run("prepare").json;
		w.draft(first.version, first.commit);
		expect(w.run("plan").json).toMatchObject({ action: "skip", code: "draft-waiting" });
		w.note("splits");
		expect(w.run("plan").json).toMatchObject({ action: "prepare", version: first.version, replaces: first.commit });
		const second = w.run("prepare").json;
		const replaced = w.run("replace-draft", `v${second.version}`, second.commit);
		expect(replaced.code, replaced.stderr).toBe(0);
		expect(w.state().releases.filter((r) => r.draft)).toEqual([]);
		expect(w.git("ls-remote", "--heads", "origin", "release-candidate/*").split("\n")).toEqual([`${second.commit}\trefs/heads/${second.branch}`]);
	});

	test("does not start a second build of a version that is building", () => {
		const w = world();
		w.note("tabs");
		w.set((s) => s.building.push({ status: "in_progress", display_title: "Release v1.0.0-alpha.2" }));
		expect(w.run("plan").json).toMatchObject({ action: "skip", code: "building" });
	});
});

describe("publish", () => {
	const waiting = () => {
		const w = world();
		w.note("tabs");
		const c = w.run("prepare").json;
		return { w, c };
	};
	const failed = (json: Result) => json.checks.filter((c) => !c.ok).map((c) => c.id);

	test("--dry-run accepts the draft of the candidate and publishes nothing", () => {
		const { w, c } = waiting();
		w.draft(c.version, c.commit);
		const r = w.run("publish", "--dry-run");
		expect(failed(r.json)).toEqual([]);
		expect(r.code, r.stderr).toBe(0);
		expect(w.state().releases[0]!.draft).toBe(true);
		expect(w.remote(`refs/tags/v${c.version}`)).toBe("");
	});

	test("CI off: the alpha is published without a test run, and says that nothing was tested", () => {
		const { w, c } = waiting();
		w.draft(c.version, c.commit);
		w.set((s) => (s.ci = [{ head_sha: c.commit, head_branch: "release-candidate", status: "completed", conclusion: "success", display_title: "CI [off, nothing tested] x" }]));
		const r = w.run("publish", "--dry-run");
		expect(r.code, r.stderr).toBe(0);
		expect(r.json.checks.find((x) => x.id === "ci")).toMatchObject({ ok: true, detail: "CI is off, nothing was tested on this commit" });
	});

	test("refuses a draft whose files come from another commit", () => {
		const { w, c } = waiting();
		w.draft(c.version, c.commit, c.base);
		const r = w.run("publish", "--yes");
		expect(r.code).toBe(1);
		expect(failed(r.json)).toEqual(["manifest"]);
		expect(w.state().releases[0]!.draft).toBe(true);
	});

	test("refuses a release commit that changes more than version files", () => {
		const { w, c } = waiting();
		w.git("switch", "-qd", c.commit);
		w.write("crates/atlas-cli/src/lib.rs", "pub fn extra() {}\n");
		w.git("commit", "-qam", "extra", "--amend");
		const bad = w.git("rev-parse", "HEAD");
		w.git("push", "-qf", "origin", `HEAD:refs/heads/${c.branch}`);
		w.git("switch", "-q", "main");
		w.draft(c.version, bad);
		expect(failed(w.run("publish", "--yes").json)).toEqual(["release-commit"]);
	});

	test("an asset replaced after SHA256SUMS was written is refused", () => {
		const { w, c } = waiting();
		w.draft(c.version, c.commit);
		w.set((s) => (s.releases[0]!.files["atlas.tar.gz"] = "not listed"));
		expect(failed(w.run("publish", "--yes").json)).toEqual(["assets"]);
	});

	test("a file the release workflow did not attest is refused, even when SHA256SUMS lists it", () => {
		const { w, c } = waiting();
		w.draft(c.version, c.commit);
		w.set((s) => {
			const r = s.releases[0]!;
			r.files["atlas.tar.gz"] = "swapped";
			r.files.SHA256SUMS += `${new Bun.CryptoHasher("sha256").update("swapped").digest("hex")}  atlas.tar.gz\n`;
		});
		expect(failed(w.run("publish", "--yes").json)).toEqual(["attestation"]);
		expect(w.state().releases[0]!.draft).toBe(true);
	});

	/** A machine that deploys the site: Cloudflare variables, one media file in the manifest, and a `site:deploy` that exits `exit`. */
	const deploying = (w: ReturnType<typeof world>, exit: number, media: string | null = "film") => {
		w.write("site/public/media/manifest.json", JSON.stringify({ files: { "film.mp4": { sha256: new Bun.CryptoHasher("sha256").update("film").digest("hex"), bytes: 4 } } }));
		for (const file of ["scripts/fetch-media.ts", "scripts/lib/media.ts"]) w.write(file, readFileSync(join(import.meta.dir, "..", file), "utf8"));
		w.write("package.json", JSON.stringify({ scripts: { "site:deploy": `exit ${exit}` } }));
		w.write(".gitignore", "target\nsite/public/media/*.mp4\n");
		w.commit("chore: site");
		if (media !== null) w.write("site/public/media/film.mp4", media);
		Object.assign(w.env, { CLOUDFLARE_API_TOKEN: "t", CLOUDFLARE_ACCOUNT_ID: "a" });
	};

	test.skipIf(process.platform === "win32")("a failed site deploy fails the publish, after every other step, saying what to run", () => {
		const w = world();
		deploying(w, 1);
		w.note("tabs");
		const c = w.run("prepare").json;
		w.draft(c.version, c.commit);
		const r = w.run("publish", "--yes");
		expect(r.code, r.stderr).toBe(1);
		expect(w.state().releases[0]!.draft, r.stderr).toBe(false);
		expect(w.state().prs).toEqual([`chore/release-v${c.version}`]);
		const last = r.stderr.slice(r.stderr.lastIndexOf("✗"));
		expect(last).toContain(`v${c.version} IS PUBLISHED`);
		expect(last).toContain("bun scripts/fetch-media.ts");
		expect(last).toContain("bun run site:deploy");
	});

	test("refuses to publish on a machine that deploys the site without its media", () => {
		const w = world();
		deploying(w, 0, null);
		w.note("tabs");
		const c = w.run("prepare").json;
		w.draft(c.version, c.commit);
		const r = w.run("publish", "--yes");
		expect(r.code).toBe(1);
		expect(failed(r.json)).toEqual(["site-media"]);
		expect(w.state().releases[0]!.draft).toBe(true);
	});

	// Publishing signs with release-sign.sh, which needs the fake `gh` on PATH: the owner publishes from macOS or Linux.
	test.skipIf(process.platform === "win32")("tags the commit, closes the notice, proposes the sync and is idempotent; the next release repeats nothing", () => {
		const { w, c } = waiting();
		w.draft(c.version, c.commit);
		w.set((s) => s.issues.push({ number: 7, title: `Daily release v${c.version}`, body: "", state: "OPEN", comments: 0 }));
		const later = w.note("splits");
		const r = w.run("publish", "--yes");
		expect(r.code, r.stderr).toBe(0);
		expect(w.remote(`refs/tags/v${c.version}`)).toBe(c.commit);
		expect(w.remote("refs/heads/main")).toBe(later);
		expect(w.state().issues[0]!.state).toBe("CLOSED");
		expect(w.git("ls-remote", "--heads", "origin", "release-candidate/*")).toBe("");

		const sync = `chore/release-v${c.version}`;
		w.git("fetch", "-q", "--tags", "origin");
		expect(w.state().prs).toEqual([sync]);
		expect(w.show(`origin/${sync}`, "crates/atlas-cli/Cargo.toml")).toContain(c.version);
		expect(w.show(`origin/${sync}`, "CHANGELOG.md")).toContain(`## [${c.version}]`);
		expect(w.git("ls-tree", "--name-only", `origin/${sync}`, "changes/")).toBe("changes/splits.md");

		expect(w.run("publish", `v${c.version}`, "--yes").code).toBe(0);
		expect(w.state().prs).toEqual([sync]);

		// The sync PR is not merged: the next candidate still releases only what is new, and keeps the released section.
		const next = w.run("prepare").json;
		expect(next).toMatchObject({ action: "prepare", version: "1.0.0-alpha.3", notes: ["changes/splits.md"] });
		const log = w.show(next.commit, "CHANGELOG.md");
		expect(log.indexOf("## [1.0.0-alpha.3]")).toBeLessThan(log.indexOf(`## [${c.version}]`));
		expect(log.match(/The tabs thing/g)).toHaveLength(1);
	});
});

describe("tell", () => {
	test("opens one issue per version, edits it quietly, and comments only when a failed build becomes ready", () => {
		const w = world();
		w.note("tabs");
		const c = w.run("prepare").json;
		w.git("switch", "-qd", c.commit);
		const tell = (result: string) => w.run("tell", `v${c.version}`, "--result", result);
		tell("failure");
		tell("failure");
		expect(w.state().issues).toHaveLength(1);
		expect(w.state().issues[0]!.comments).toBe(0);
		// A release with a hand-written introduction: its bullets are not changes.
		w.write("CHANGELOG.md", readFileSync(join(w.root, "CHANGELOG.md"), "utf8").replace(/(## \[1\.0\.0-alpha\.2\][^\n]*\n)/, "$1\nAlso:\n- **Intro highlight.** Not an entry.\n"));
		tell("success");
		tell("success");
		const [issue] = w.state().issues;
		expect(issue!.body).toContain("1 change(s) (1 added)");
		expect(issue!.body).not.toContain("Intro highlight");
		expect(issue!.comments).toBe(1);
		expect(issue!.body).toContain("The tabs thing");
		expect(issue!.body).toContain(`bun run release:publish v${c.version}`);
	});
});

describe("yank", () => {
	test("takes a published version off every channel on main and gives it back", () => {
		const w = world();
		w.set((s) => {
			s.releases.unshift({ id: 2, tag_name: "v1.0.0-alpha.2", draft: false, target_commitish: "main", files: {}, attested: [] });
			s.latest = "v1.0.0-alpha.2";
		});
		const list = () => {
			w.git("fetch", "-q", "origin");
			return JSON.parse(w.show("origin/main", "data/yanked.json")).yanked;
		};
		expect(w.run("yank", "1.0.0-alpha.2", "--reason", "eats files", "--dry-run").code).toBe(0);
		expect(list()).toEqual([]);
		expect(w.run("yank", "v1.0.0-alpha.2", "--reason", "eats files").code).toBe(0);
		expect(list()).toEqual([{ version: "1.0.0-alpha.2", reason: "eats files", replacement: "1.0.0-alpha.1" }]);
		expect(w.state().latest).toBe("v1.0.0-alpha.1");
		const head = w.git("rev-parse", "origin/main");
		w.run("yank", "1.0.0-alpha.2", "--reason", "eats files");
		list();
		expect(w.git("rev-parse", "origin/main")).toBe(head);
		expect(w.run("yank", "1.0.0-alpha.2", "--undo").code).toBe(0);
		expect(list()).toEqual([]);
		expect(w.state().latest).toBe("v1.0.0-alpha.2");
	});

	test("refuses a version that was never published", () => {
		const w = world();
		expect(w.run("yank", "9.9.9", "--reason", "x").code).toBe(1);
		expect(existsSync(join(w.root, "data/yanked.json"))).toBe(true);
	});
});
