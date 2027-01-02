#!/usr/bin/env bun
// The daily release (docs/release.md, "The daily release"): from a green main with something new, a release commit is
// made OFF main and release.yml builds it into a draft. No tag and no push to main: publishing the draft, which only the
// owner does (`bun run release:publish`), creates the tag on that commit.
//
//   plan                      what would happen today, and why
//   prepare                   the release commit on release-candidate/<main>, its CI and its build (daily-release.yml)
//   replace-draft vX <sha>    release.yml, before it creates the draft: drop older candidate drafts and branches
//   tell vX --result r        release.yml, at the end: one issue per version, three lines and the command
//   publish [vX]              check the draft is the commit it says, sign, publish, propose the sync into main
//   yank <version>            the way back: data/yanked.json on main (--reason, --replacement, --undo)
//   stamp <version>           write a version into the checkout (release.sh and `prepare` share it)
//
// Every command takes --json and --root; those that write or send take --dry-run. Exit 0 done or nothing to do,
// 1 refused, 2 usage. `GH` replaces the gh binary (scripts/gh.ts).

import { appendFileSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { joinNotes, parseNote, readNotes } from "./changes.ts";
import { ghCommand } from "./gh.ts";
import { CI_OFF, MACOS_LEFT_OUT } from "./pr-merge-decide.ts";
import { OWN_VERSION, stampManifest } from "./release-bump.ts";
import { sectionOf } from "./release-notes.ts";
import { channelOfTag, nextVersion, readState } from "./release-version.ts";

const REPO = process.env.GITHUB_REPOSITORY || "codeatlasdev/atlas";
const CANDIDATE = "release-candidate/";
/** A change whose areas are all of these ships in no app or CLI: it alone is not worth a release. */
const NOT_SHIPPED = ["contributors", "docs", "site"];

class Refused extends Error {
	constructor(
		message: string,
		readonly code = 1,
	) {
		super(message);
	}
}

let root = join(import.meta.dir, "..");
/** Human progress goes to stderr: stdout of --json is one object. */
const say = (line: string) => console.error(line);

function exec(cmd: string[], cwd = root) {
	const r = Bun.spawnSync(cmd, { cwd, stdout: "pipe", stderr: "pipe", env: process.env });
	return { ok: r.exitCode === 0, out: r.stdout.toString().trim(), err: r.stderr.toString().trim() };
}
function must(cmd: string[], cwd = root): string {
	const r = exec(cmd, cwd);
	if (!r.ok) throw new Refused(`${cmd.join(" ")} failed: ${r.err || r.out}`);
	return r.out;
}
const git = (...args: string[]) => must(["git", ...args]);
const gitOk = (...args: string[]) => exec(["git", ...args]).ok;
const gh = (...args: string[]) => must([...ghCommand(), ...args]);
const api = <T>(path: string): T => JSON.parse(gh("api", `repos/${REPO}/${path}`));

const bare = (v: string) => v.replace(/^v/, "");
const newestFirst = (a: string, b: string) => Bun.semver.order(bare(b), bare(a));
const lines = (s: string) => s.split("\n").filter(Boolean);
/** Commit of a tag on origin, "" when there is none. */
const remoteTag = (tag: string) => lines(git("ls-remote", "--tags", "origin", `refs/tags/${tag}`, `refs/tags/${tag}^{}`)).at(-1)?.split("\t")[0] ?? "";

interface Release {
	id: number;
	tag_name: string;
	draft: boolean;
	target_commitish: string;
	html_url?: string;
	assets: { name: string; digest?: string | null }[];
}
const releases = () => api<Release[]>("releases?per_page=30").filter((r) => channelOfTag(r.tag_name)).sort((a, b) => newestFirst(a.tag_name, b.tag_name));

interface CiRun {
	status: string;
	conclusion: string | null;
	display_title: string;
	event?: string;
}
/** Whether the maintainer has CI off: the newest run that main started by itself tested nothing. An alpha then asks CI for
 * nothing and no old verdict holds it back; its proof is the local gate (scripts/checks/proof.ts). */
function ciIsOff(): boolean {
	const { workflow_runs } = api<{ workflow_runs: CiRun[] }>("actions/workflows/ci.yml/runs?branch=main&per_page=30");
	return workflow_runs.find((r) => r.event !== "workflow_dispatch")?.display_title.includes(CI_OFF) ?? false;
}
/** The newest finished CI run that says something: not cancelled, not one while CI was off, and not a dispatch that left
 * macOS out. undefined: nothing tested it. */
function ciVerdict(query: string): "success" | "failure" | undefined {
	const { workflow_runs } = api<{ workflow_runs: CiRun[] }>(`actions/workflows/ci.yml/runs?${query}&per_page=30`);
	const run = workflow_runs.find((r) => r.status === "completed" && ["success", "failure", "timed_out"].includes(r.conclusion ?? "") && !r.display_title.includes(MACOS_LEFT_OUT) && !r.display_title.includes(CI_OFF));
	return run && (run.conclusion === "success" ? "success" : "failure");
}

// --- what is released and what waits ---------------------------------------------------------------------------

/** The newest release tag that was cut from this line of main (a release commit's parent is on it). */
function lastRelease(): string | undefined {
	return lines(git("tag", "-l", "v*"))
		.filter((t) => channelOfTag(t))
		.sort(newestFirst)
		.find((t) => gitOk("merge-base", "--is-ancestor", `${t}^`, "HEAD"));
}

/** `changes/` at a commit, as `path` -> blob. */
function notesAt(rev: string): Map<string, string> {
	return new Map(
		lines(git("ls-tree", "-r", rev, "--", "changes"))
			.map((l) => /^\S+ blob (\S+)\t(.+\.md)$/.exec(l))
			.filter((m) => m !== null)
			.map((m) => [m[2]!, m[1]!]),
	);
}

/** Notes of `rev` that no release has carried: main keeps them until the sync PR of a daily release is merged. */
function pendingNotes(rev: string, last: string | undefined): string[] {
	const released = last ? notesAt(`${last}^`) : new Map<string, string>();
	return [...notesAt(rev)].filter(([file, blob]) => released.get(file) !== blob).map(([file]) => file);
}

export interface Plan {
	action: "prepare" | "skip";
	code?: "nothing-new" | "main-red" | "draft-waiting" | "building";
	reason: string;
	version?: string;
	base?: string;
	notes?: string[];
	/** Release commit of the draft this run makes obsolete. */
	replaces?: string;
}

async function plan(): Promise<Plan> {
	git("fetch", "--quiet", "--tags", "origin");
	const base = git("rev-parse", "HEAD");
	if (base !== git("rev-parse", "origin/main")) throw new Refused("plan and prepare run on an up-to-date main");
	const skip = (code: Plan["code"], reason: string): Plan => ({ action: "skip", code, reason, base });
	const last = lastRelease();
	const notes = pendingNotes("HEAD", last);
	const noticed = notes.some((file) => {
		const note = parseNote(file, git("show", `HEAD:${file}`));
		// A note that does not parse is the changelog lint's finding; it must not hold a release back silently.
		return typeof note === "string" || note.areas.some((a) => !NOT_SHIPPED.includes(a));
	});
	if (!noticed) return skip("nothing-new", `nothing a person would notice since ${last ?? "the start"}`);
	if (ciVerdict("branch=main") === "failure" && !ciIsOff()) return skip("main-red", "the last finished CI run on main failed");

	const cwd = process.cwd();
	process.chdir(root);
	const next = nextVersion(await readState("alpha", { forceSoak: false })).version;
	process.chdir(cwd);
	if (!next) throw new Refused("release-version.ts found no next alpha (bun scripts/release-version.ts next --request alpha)");

	const { workflow_runs } = api<{ workflow_runs: CiRun[] }>("actions/workflows/release.yml/runs?per_page=10");
	if (workflow_runs.some((r) => r.status !== "completed" && r.display_title === `Release v${next}`)) return skip("building", `v${next} is building`);

	const draft = releases().find((r) => r.draft && r.tag_name === `v${next}`);
	let replaces: string | undefined;
	if (draft) {
		const sha = draft.target_commitish;
		git("fetch", "--quiet", "origin", sha);
		const held = pendingNotes(`${sha}^`, last);
		if (held.join() === notes.join()) return skip("draft-waiting", `v${next} waits to be published and main has nothing new for it`);
		replaces = sha;
	}
	return { action: "prepare", reason: `${notes.length} change(s) since ${last ?? "the start"}`, version: next, base, notes, replaces };
}

// --- stamp ------------------------------------------------------------------------------------------------------

/** `## [x]` sections of the last release's changelog that `text` does not have, put back above its released ones. */
function restoreSections(text: string, released: string): string {
	const sections = released.split(/^(?=## \[)/m).filter((s) => /^## \[\d/.test(s));
	const missing = sections.filter((s) => !text.includes(s.slice(0, s.indexOf("]") + 1)));
	if (missing.length === 0) return text;
	const at = text.search(/^## \[\d/m);
	const where = at < 0 ? text.length : at;
	return text.slice(0, where) + missing.map((s) => `${s.replace(/\n+$/, "")}\n\n`).join("") + text.slice(where);
}

/** Write `version` into the checkout: crate versions, Cargo.lock, and (with `join`) its changelog section. */
function stamp(version: string, join_ = true): string[] {
	const last = lastRelease();
	const changelog = join(root, "CHANGELOG.md");
	if (last) writeFileSync(changelog, restoreSections(readFileSync(changelog, "utf8"), `${git("show", `${last}:CHANGELOG.md`)}\n`));
	const released = last ? notesAt(`${last}^`) : new Map<string, string>();
	for (const [file, blob] of released) {
		const path = join(root, file);
		if (existsSync(path) && git("hash-object", file) === blob) rmSync(path);
	}
	for (const file of lines(git("ls-files", "crates/*/Cargo.toml")).filter((f) => !OWN_VERSION.has(f))) {
		const path = join(root, file);
		writeFileSync(path, stampManifest(readFileSync(path, "utf8"), version));
	}
	must(["cargo", "update", "--workspace", "--offline", "--quiet"]);
	if (!join_) return [];
	const { notes, problems } = readNotes(root);
	if (problems.length) throw new Refused(problems.map((p) => `${p.file}: ${p.message}`).join("\n"));
	writeFileSync(changelog, joinNotes(readFileSync(changelog, "utf8"), notes, version, new Date().toISOString().slice(0, 10)).text);
	for (const n of notes) rmSync(join(root, n.file));
	return notes.map((n) => n.file);
}

/** Run `work` in a throwaway worktree of `rev`, so the checkout the person is in is never touched. */
function inWorktree<T>(rev: string, work: () => T): T {
	const main = root;
	const dir = join(mkdtempSync(join(tmpdir(), "atlas-release-")), "wt");
	git("worktree", "add", "--quiet", "--detach", dir, rev);
	root = dir;
	try {
		return work();
	} finally {
		root = main;
		exec(["git", "worktree", "remove", "--force", dir]);
	}
}

function commitAll(message: string): string {
	git("add", "--update");
	git("commit", "--quiet", "-s", "-m", message);
	return git("rev-parse", "HEAD");
}

// --- prepare ----------------------------------------------------------------------------------------------------

async function prepare(dry: boolean) {
	const p = await plan();
	if (p.action === "skip") return p;
	const tag = `v${p.version}`;
	const branch = `${CANDIDATE}${p.base!.slice(0, 12)}`;
	if (dry) return { ...p, dryRun: true, branch };
	// A second run for the same main reuses the commit: its CI result still counts.
	let commit = git("ls-remote", "--heads", "origin", `refs/heads/${branch}`).split("\t")[0]!;
	if (commit) git("fetch", "--quiet", "origin", commit);
	else
		commit = inWorktree(p.base!, () => {
			stamp(p.version!);
			const sha = commitAll(`chore(release): ${tag}`);
			git("push", "--quiet", "origin", `${sha}:refs/heads/${branch}`);
			return sha;
		});
	// The full CI on every OS of exactly the commit that is built; release.yml's gate waits for it. Off: nothing runs.
	if (ciVerdict(`head_sha=${commit}`) !== "success" && !ciIsOff()) gh("workflow", "run", "ci.yml", "--repo", REPO, "--ref", branch);
	gh("workflow", "run", "release.yml", "--repo", REPO, "--ref", "main", "-f", `tag=${tag}`, "-f", `commit=${commit}`);
	return { ...p, branch, commit };
}

// --- in release.yml ---------------------------------------------------------------------------------------------

function deleteCandidates(keep?: string) {
	for (const { ref } of api<{ ref: string }[]>(`git/matching-refs/heads/${CANDIDATE}`)) {
		if (keep && git("ls-remote", "origin", ref).split("\t")[0] === keep) continue;
		gh("api", "-X", "DELETE", `repos/${REPO}/git/${ref}`);
	}
}

/** Never two drafts: drop this version's, and any other draft without a tag (an older candidate). */
function replaceDraft(tag: string, commit: string, dry: boolean) {
	const gone = releases().filter((r) => r.draft && (r.tag_name === tag || !remoteTag(r.tag_name)));
	if (!dry) {
		for (const r of gone) gh("api", "-X", "DELETE", `repos/${REPO}/releases/${r.id}`);
		deleteCandidates(commit);
	}
	return { deleted: gone.map((r) => r.tag_name), dryRun: dry };
}

const noticeTitle = (tag: string) => `Daily release ${tag}`;
interface Issue {
	number: number;
	title: string;
	body: string;
	state: string;
}
const findNotice = (tag: string) =>
	(JSON.parse(gh("issue", "list", "--repo", REPO, "--state", "all", "--search", `"${noticeTitle(tag)}" in:title`, "--json", "number,title,body,state")) as Issue[]).find((i) => i.title === noticeTitle(tag));

/** The three lines the owner reads. The changelog section comes from the release commit that is checked out. */
function notice(tag: string, result: "ready" | "failed", runUrl: string): string {
	if (result === "failed")
		return `Atlas ${bare(tag)} did not build, so there is nothing to publish and nobody received anything.\nWhat failed: ${runUrl}\nThe next daily run tries again; to try now: \`gh workflow run daily-release.yml\`.`;
	const section = sectionOf(readFileSync(join(root, "CHANGELOG.md"), "utf8"), bare(tag));
	const counts: Record<string, number> = {};
	const titles: string[] = [];
	let heading = "";
	for (const line of section.split("\n")) {
		if (line.startsWith("### ")) heading = line.slice(4).trim().toLowerCase();
		else if (heading && line.startsWith("- ")) {
			counts[heading] = (counts[heading] ?? 0) + 1;
			const title = /^- \*\*(.+?)\.?\*\*/.exec(line)?.[1];
			if (title) titles.push(title);
		}
	}
	const total = Object.values(counts).reduce((a, b) => a + b, 0);
	const kinds = Object.entries(counts).map(([k, n]) => `${n} ${k}`).join(", ");
	const more = titles.length > 3 ? `; and ${titles.length - 3} more` : "";
	return `Atlas ${bare(tag)} is built, checked and waiting as a draft: ${total} change(s) (${kinds}).\nIn it: ${titles.slice(0, 3).join("; ")}${more}.\nPublish it (signs with your key): \`bun run release:publish ${tag}\`. Until then nobody receives it.`;
}

function tell(tag: string, outcome: string, runUrl: string, dry: boolean) {
	const state = outcome === "success" ? "ready" : "failed";
	const owner = process.env.RELEASE_OWNER || "mvilacad";
	const marker = `<!-- atlas-daily-release:${state} -->`;
	const text = notice(tag, state, runUrl);
	const body = `${marker}\n${text}\n\n@${owner}\n`;
	const have = findNotice(tag);
	// GitHub sends mail for a new issue and a new comment, not for an edit: that is "told once".
	const action = !have ? "created" : have.body === body ? "unchanged" : state === "ready" && !have.body.includes(marker) ? "commented" : "edited";
	if (!dry) {
		if (!have) gh("issue", "create", "--repo", REPO, "--title", noticeTitle(tag), "--body", body, "--assignee", owner);
		else if (action !== "unchanged") {
			gh("issue", "edit", String(have.number), "--repo", REPO, "--body", body);
			if (action === "commented") gh("issue", "comment", String(have.number), "--repo", REPO, "--body", text);
		}
	}
	return { tag, state, action, text, dryRun: dry };
}

// --- publish ----------------------------------------------------------------------------------------------------

interface Check {
	id: string;
	ok: boolean;
	detail: string;
}

/** Only what writing a version changes: crate versions, their lock lines, the changelog, and notes that left. */
function releaseCommitProblems(commit: string): string[] {
	const bad = lines(git("diff", "--name-status", "--no-renames", `${commit}^`, commit)).filter(
		(l) => !/^M\t(Cargo\.toml|Cargo\.lock|CHANGELOG\.md|crates\/[^/]+\/Cargo\.toml)$/.test(l) && !/^D\tchanges\/[^/]+\.md$/.test(l),
	);
	const edits = lines(git("diff", "-U0", `${commit}^`, commit, "--", "Cargo.toml", "Cargo.lock", "crates/*/Cargo.toml")).filter(
		(l) => /^[+-](?![+-]{2} )/.test(l) && !/^[+-]version = "[^"]*"$/.test(l),
	);
	return [...bad, ...edits];
}

function checkDraft(release: Release, commit: string, tagged: boolean): { checks: Check[]; sums: string } {
	const tag = release.tag_name;
	const version = bare(tag);
	const checks: Check[] = [];
	const check = (id: string, problem: string | undefined, fine: string) => checks.push({ id, ok: !problem, detail: problem || fine });
	const dir = mkdtempSync(join(tmpdir(), "atlas-draft-"));
	const download = (name: string) => {
		const r = exec([...ghCommand(), "release", "download", tag, "--repo", REPO, "-p", name, "-D", dir]);
		return r.ok ? readFileSync(join(dir, name), "utf8") : "";
	};

	const newer = releases().find((r) => !r.draft && Bun.semver.order(bare(r.tag_name), version) >= 0);
	check("newest", newer && `${newer.tag_name} is already published: this draft is obsolete`, "newer than every published release");

	const manifest = download("manifest.json");
	const m = manifest ? (JSON.parse(manifest) as { version?: string; commit?: string }) : {};
	check("manifest", m.commit !== commit || m.version !== version ? `manifest.json says ${m.version} of ${m.commit}, expected ${version} of ${commit}` : undefined, `built from ${commit}`);

	const sumsText = download("SHA256SUMS");
	const sums = new Map(lines(sumsText).map((l) => [l.slice(66), l.slice(0, 64)]));
	const listed = release.assets.filter((a) => !/^SHA256SUMS(\.sig)?$|\.sha256$/.test(a.name));
	const wrong = [
		...listed.filter((a) => a.digest !== `sha256:${sums.get(a.name)}`).map((a) => a.name),
		...[...sums.keys()].filter((n) => !listed.some((a) => a.name === n)),
	];
	check("assets", !sums.size ? "no SHA256SUMS in the draft" : wrong.length ? `not what SHA256SUMS lists: ${wrong.join(", ")}` : undefined, `${listed.length} file(s) match SHA256SUMS`);

	// One attestation of the release workflow lists every file of SHA256SUMS. A daily draft was built by a run of main.
	const attest = exec([...ghCommand(), "attestation", "verify", join(dir, "manifest.json"), "--repo", REPO, "--signer-workflow", `${REPO}/.github/workflows/release.yml`, ...(tagged ? [] : ["--source-ref", "refs/heads/main"]), "--format", "json"]);
	const attested = new Set<string>();
	if (manifest && attest.ok) {
		const found = JSON.parse(attest.out) as { verificationResult: { statement: { subject: { name: string; digest: { sha256: string } }[] } } }[];
		for (const s of found.flatMap((f) => f.verificationResult.statement.subject)) attested.add(`${s.digest.sha256}  ${s.name}`);
	}
	const unattested = lines(sumsText).filter((l) => !attested.has(l)).map((l) => l.slice(66));
	check(
		"attestation",
		!attested.size ? `manifest.json has no attestation of this repository's release workflow: ${attest.err}` : unattested.length ? `not attested by the release workflow: ${unattested.join(", ")}` : undefined,
		"every file attested by the release workflow",
	);

	git("fetch", "--quiet", "origin", "main", commit);
	const offMain = !tagged && !gitOk("merge-base", "--is-ancestor", `${commit}^`, "origin/main");
	const extra = releaseCommitProblems(commit);
	check(
		"release-commit",
		offMain ? `${commit.slice(0, 12)} does not sit on main` : extra.length ? `changes more than the version: ${extra.slice(0, 5).join(" | ")}` : undefined,
		"main plus version files only",
	);
	const cargo = git("show", `${commit}:crates/atlas-cli/Cargo.toml`);
	check("version", cargo.includes(`version = "${version}"`) ? undefined : `the commit is not ${version}`, version);
	const ci = ciVerdict(`head_sha=${commit}`);
	// While CI is off an alpha goes on untested, and says so; a failed run still stops it.
	const passes = ci === "success" || (ci === undefined && channelOfTag(tag) === "alpha");
	check("ci", passes ? undefined : `no successful full CI run for ${commit}: gh workflow run CI --ref <branch of it>`, ci === "success" ? "CI passed on this commit" : "CI is off, nothing was tested on this commit");
	// The deploy after publishing refuses a checkout without the site media: found out while nothing is public.
	if (deploysSite()) {
		const media = exec([process.execPath, "scripts/fetch-media.ts", "--check"]);
		check("site-media", media.ok ? undefined : `${media.err}\nFetch it: bun scripts/fetch-media.ts`, "the site media is all there");
	}
	rmSync(dir, { recursive: true, force: true });
	return { checks, sums: new Bun.CryptoHasher("sha256").update(sumsText).digest("hex") };
}

const deploysSite = () => Boolean(process.env.CLOUDFLARE_API_TOKEN && process.env.CLOUDFLARE_ACCOUNT_ID);

/**
 * After the release is public. Each step is idempotent and none can unpublish, so a failure is a warning; a site that
 * did not deploy also fails the command, after the other steps.
 */
function afterPublish(tag: string, commit: string): string[] {
	const warnings: string[] = [];
	const attempt = (what: string, step: () => void) => {
		try {
			step();
		} catch (e) {
			warnings.push(`${what}: ${(e as Error).message}`);
		}
	};
	const version = bare(tag);
	git("fetch", "--quiet", "--tags", "origin", "main");
	attempt("close the notice", () => {
		const n = findNotice(tag);
		if (n?.state === "OPEN") gh("issue", "close", String(n.number), "--repo", REPO);
	});
	attempt("delete the candidate branch", () => deleteCandidates());
	attempt("sync main (the next release does not depend on it)", () => {
		const branch = `chore/release-${tag}`;
		if (git("show", "origin/main:CHANGELOG.md").includes(`## [${version}]`)) return;
		if (git("ls-remote", "--heads", "origin", `refs/heads/${branch}`)) return;
		inWorktree("origin/main", () => {
			stamp(version, false);
			commitAll(`chore(release): record ${tag} on main`);
			git("push", "--quiet", "origin", `HEAD:refs/heads/${branch}`);
		});
		say(`▶ sync pull request: ${gh("pr", "create", "--repo", REPO, "--base", "main", "--head", branch, "--title", `chore(release): record ${tag} on main`, "--body", `${tag} was published from ${commit}, a release commit off main. This brings its version, changelog section and removed notes to main.`)}`);
	});
	let siteFailed = false;
	if (deploysSite()) {
		const r = exec(["bun", "run", "site:deploy"]);
		siteFailed = !r.ok;
		if (siteFailed) say(r.err || r.out);
	} else say("⚠ site deploy skipped (CLOUDFLARE_* not set); the site reads the release from GitHub within ~1 minute");
	attempt("tell the reporters (retry: bun run release:notify)", () => void must([process.execPath, join(import.meta.dir, "release-notify.ts"), tag]));
	if (siteFailed) {
		for (const w of warnings) say(`⚠ ${w}`);
		throw new Refused(`${tag} IS PUBLISHED, but the site is not right: 'bun run site:deploy' failed (see above). Nothing to undo. Fix the site:\n  bun scripts/fetch-media.ts\n  bun run site:deploy`);
	}
	return warnings;
}

function publish(wanted: string | undefined, opts: { dry: boolean; yes: boolean; key?: string }) {
	const all = releases();
	let tag = wanted && `v${bare(wanted)}`;
	tag ??= all.find((r) => r.draft)?.tag_name;
	if (!tag) throw new Refused("no draft waits to be published (gh release list)");
	const release = all.find((r) => r.tag_name === tag);
	if (!release) {
		// The tag is on origin and its release is missing: the build failed. Build and publish it as before.
		if (!remoteTag(tag)) throw new Refused(`there is no release and no tag ${tag}`);
		if (opts.dry) return { tag, action: "rebuild", dryRun: true };
		const r = Bun.spawnSync([process.execPath, join(import.meta.dir, "sh.ts"), join(import.meta.dir, "release.sh"), "--publish", tag], { cwd: root, stdio: ["inherit", 2, 2] });
		if (r.exitCode !== 0) throw new Refused(`release.sh --publish ${tag} failed (see above)`);
		return { tag, action: "rebuild", published: true };
	}
	const tagged = remoteTag(tag);
	const commit = tagged || release.target_commitish;
	if (!release.draft) {
		const warnings = opts.dry ? [] : afterPublish(tag, commit);
		return { tag, commit, action: "none", published: true, warnings };
	}
	const { checks, sums } = checkDraft(release, commit, Boolean(tagged));
	for (const c of checks) say(`${c.ok ? "✓" : "✗"} ${c.id}: ${c.detail}`);
	const ok = checks.every((c) => c.ok);
	if (!ok || opts.dry) return { tag, commit, action: "publish", ok, published: false, dryRun: opts.dry, checks };

	const args = [join(import.meta.dir, "release-sign.sh"), tag, ...(opts.key ? ["--key", opts.key] : []), ...(opts.yes ? ["--yes"] : [])];
	const signed = Bun.spawnSync([process.execPath, join(import.meta.dir, "sh.ts"), ...args], { cwd: root, stdio: ["inherit", 2, 2], env: { ...process.env, ATLAS_RELEASE_SUMS_SHA256: sums } });
	if (signed.exitCode !== 0) throw new Refused(`${tag} was not published: scripts/release-sign.sh failed (see above)`);
	const now = remoteTag(tag);
	if (now !== commit) throw new Refused(`${tag} is published but its tag is at ${now || "nothing"}, not ${commit}: yank it (bun run release:yank ${bare(tag)} --reason …)`);
	return { tag, commit, action: "publish", ok, published: true, checks, warnings: afterPublish(tag, commit) };
}

// --- yank -------------------------------------------------------------------------------------------------------

interface Yank {
	version: string;
	reason: string;
	replacement?: string;
}

function yank(input: string, opts: { reason?: string; replacement?: string; undo: boolean; dry: boolean }) {
	const version = bare(input);
	const published = releases().filter((r) => !r.draft).map((r) => bare(r.tag_name));
	if (!published.includes(version)) throw new Refused(`${version} is not a published release`);
	git("fetch", "--quiet", "origin", "main");
	const list = (JSON.parse(git("show", "origin/main:data/yanked.json")) as { yanked: Yank[] }).yanked;
	const bad = new Set([version, ...list.map((y) => y.version)]);
	// What people should run instead: the newest good release before it.
	const replacement = opts.replacement ? bare(opts.replacement) : published.find((v) => !bad.has(v) && Bun.semver.order(v, version) < 0);
	if (!opts.undo && !opts.reason) throw new Refused("yank needs --reason: the one line a user reads", 2);
	if (replacement && !opts.undo && (bad.has(replacement) || !published.includes(replacement))) throw new Refused(`--replacement ${replacement} must be a published version that is not yanked`);
	const next = list.filter((y) => y.version !== version);
	if (!opts.undo) next.push({ version, reason: opts.reason!, ...(replacement ? { replacement } : {}) });
	const changed = JSON.stringify(next) !== JSON.stringify(list);
	// GitHub's "Latest" is what a fresh install reads: move it off a yanked version, and back on undo.
	const latest = bare(api<{ tag_name?: string }>("releases/latest").tag_name ?? "");
	const newLatest = opts.undo ? (latest && Bun.semver.order(version, latest) > 0 ? version : undefined) : latest === version ? replacement : undefined;
	if (!opts.dry) {
		if (changed)
			inWorktree("origin/main", () => {
				writeFileSync(join(root, "data/yanked.json"), `${JSON.stringify({ yanked: next }, null, 2)}\n`);
				commitAll(`chore(release): ${opts.undo ? "restore" : "yank"} v${version}`);
				const push = exec(["git", "push", "--quiet", "origin", "HEAD:main"]);
				if (!push.ok) throw new Refused(`the push to main was refused, so nothing changed for users. It needs a maintainer's bypass:\n  ATLAS_MAINTAINER_OK=push bun run release:yank ${version} …\n${push.err}`);
			});
		if (newLatest) gh("release", "edit", `v${newLatest}`, "--repo", REPO, "--latest");
	}
	return { version, action: opts.undo ? "restore" : "yank", changed, replacement: opts.undo ? undefined : replacement, latest: newLatest, dryRun: opts.dry };
}

// --- CLI --------------------------------------------------------------------------------------------------------

const USAGE = `usage: daily-release.ts plan | prepare | replace-draft <tag> <commit> | tell <tag> --result <result> [--run <url>]
       | publish [tag] [--key FILE] [--yes] | yank <version> [--reason "…"] [--replacement v] [--undo] | stamp <version>
       (all: --json --dry-run --root <checkout>)`;
const VALUES = ["--root", "--result", "--run", "--key", "--reason", "--replacement"];
const BOOLS = ["--json", "--dry-run", "--yes", "--undo"];

async function main(argv: string[]) {
	const flags = new Map<string, string>();
	const words: string[] = [];
	for (let i = 0; i < argv.length; i++) {
		const a = argv[i]!;
		if (VALUES.includes(a) && i + 1 < argv.length) flags.set(a, argv[++i]!);
		else if (BOOLS.includes(a)) flags.set(a, "1");
		else if (a.startsWith("--")) throw new Refused(`unknown or incomplete flag ${a}\n${USAGE}`, 2);
		else words.push(a);
	}
	root = flags.get("--root") ?? root;
	const dry = flags.has("--dry-run");
	const [cmd, a1, a2] = words;
	const usage = () => new Refused(USAGE, 2);
	let result: object;
	if (cmd === "plan") result = await plan();
	else if (cmd === "prepare") result = await prepare(dry);
	else if (cmd === "replace-draft" && a1 && a2) result = replaceDraft(a1, a2, dry);
	else if (cmd === "tell" && a1 && flags.has("--result")) result = tell(a1, flags.get("--result")!, flags.get("--run") ?? "", dry);
	else if (cmd === "publish") result = publish(a1, { dry, yes: flags.has("--yes"), key: flags.get("--key") });
	else if (cmd === "yank" && a1) result = yank(a1, { reason: flags.get("--reason"), replacement: flags.get("--replacement"), undo: flags.has("--undo"), dry });
	else if (cmd === "stamp" && a1) result = dry ? { version: bare(a1), dryRun: true } : { version: bare(a1), joined: stamp(bare(a1)) };
	else throw usage();
	const json = JSON.stringify(result);
	console.log(flags.has("--json") ? json : JSON.stringify(result, null, 2));
	if (process.env.GITHUB_STEP_SUMMARY) appendFileSync(process.env.GITHUB_STEP_SUMMARY, `\`\`\`json\n${JSON.stringify(result, null, 2)}\n\`\`\`\n`);
	return (result as { ok?: boolean }).ok === false ? 1 : 0;
}

if (import.meta.main) {
	try {
		process.exit(await main(process.argv.slice(2)));
	} catch (e) {
		if (!(e instanceof Refused)) throw e;
		if (process.argv.includes("--json")) console.log(JSON.stringify({ error: e.message }));
		console.error(`✗ ${e.message}`);
		process.exit(e.code);
	}
}
