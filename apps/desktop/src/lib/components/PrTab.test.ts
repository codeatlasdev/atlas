// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, mock, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { m } from "#lib/i18n/m.ts";

// Incident (#506): the Pull request tab of a folder that is not a repository said only "No pull request for this
// branch." with a Create pull request button. The real tab and stores run against REAL git in throwaway folders; the
// IPC mock only does what hostd's `exec` does (run the program in the folder). `gh` answers are the outputs recorded
// from the real gh (src/lib/__fixtures__/gh), chosen per scenario.
let root;
let globalConfig;
let dir = "";
/** What `gh` does in this scenario: `auth` and `view` are recorded results, or `missing` (no such program). */
let gh = {};
let ghCalls = [];
/** `gh` subcommands that do not answer until released. */
let held = {};
const decoder = new TextDecoder();
const b64 = (s) => Buffer.from(s).toString("base64");

const env = () => ({
	PATH: process.env.PATH,
	HOME: root,
	GIT_CONFIG_GLOBAL: globalConfig,
	GIT_CONFIG_NOSYSTEM: "1",
	GIT_TERMINAL_PROMPT: "0",
	LC_ALL: "C",
});
const git = (args, cwd = dir) => {
	const p = Bun.spawnSync(["git", ...args], { cwd, env: env(), stdin: "ignore" });
	return { code: p.exitCode, stdout: decoder.decode(p.stdout), stderr: decoder.decode(p.stderr) };
};
const fixture = (name) =>
	JSON.parse(readFileSync(join(import.meta.dir, "..", "__fixtures__", "gh", `${name}.json`), "utf8")).result;

function exec({ cwd, argv }) {
	let r;
	if (argv[0] === "gh") {
		ghCalls.push(argv.slice(1, 3).join(" "));
		const key =
			argv[1] === "auth"
				? "auth"
				: ["checks", "comment", "ready", "create"].includes(argv[2])
					? argv[2]
					: "view";
		if (gh[key] === "missing") throw "gh: No such file or directory (os error 2)";
		r = gh[key] ?? { code: 1, stdout: "", stderr: `unexpected gh ${argv.slice(1).join(" ")}` };
	} else {
		const p = Bun.spawnSync(argv, { cwd, env: env(), stdin: "ignore" });
		r = { code: p.exitCode, stdout: decoder.decode(p.stdout), stderr: decoder.decode(p.stderr) };
	}
	return { code: r.code, stdout: b64(r.stdout), stderr: b64(r.stderr), timed_out: false };
}

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		if (cmd === "host_call" && args.cmd === "exec") {
			const { argv } = args.args;
			await held[argv[0] === "gh" ? argv[2] : ""];
			return exec(args.args);
		}
		if (cmd === "git_status") return { base: "HEAD" };
		if (cmd === "git_run") {
			const p = Bun.spawnSync(["git", "-C", dir, ...args.args], { env: env(), stdin: "ignore" });
			return { code: p.exitCode, stdout: decoder.decode(p.stdout), stderr: decoder.decode(p.stderr) };
		}
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));
// Other suites replace these two for the whole run; this one needs the real modules over the IPC above.
const realApi = await import("../api.ts?real");
await mockModule("#lib/api.ts", () => realApi);
const realHost = await import("../host.ts?real");
await mockModule("#lib/host.ts", () => realHost);

// The status feed over real git: what Source Control and the Explorer share, minus Tauri's event listener.
const { createGitStatusFeed } = await import("#lib/stores/gitStatusFeed.ts");
const feed = createGitStatusFeed({
	fetch: async () => {
		const branch = git(["branch", "--show-current"]).stdout.trim() || null;
		const up = git(["rev-parse", "--abbrev-ref", "@{u}"]);
		return {
			branch,
			upstream: up.code === 0 ? up.stdout.trim() : null,
			ab: null,
			base: "HEAD",
			vs_base: null,
			entries: [],
			operation: null,
		};
	},
	listen: async () => () => {},
	delay: 20,
	maxWait: 200,
	now: () => Date.now(),
	setTimeout: (fn, ms) => window.setTimeout(fn, ms),
	clearTimeout: (id) => window.clearTimeout(id),
});
await mockModule("#lib/stores/gitStatus.ts", () => ({ gitStatus: feed }));
// The branch picker pulls the palette in: only that it is asked to open matters here.
let picker = 0;
await mockModule("#lib/stores/branch.svelte.ts", () => ({
	openBranchPicker: async () => void picker++,
	branchPicker: {},
	branchItems: () => [],
	createBranchItems: () => [],
}));

await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Spinner",
	"EmptyState",
	"StatusChip",
	"TextArea",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"Dialog",
	"Checkbox",
	"TextField",
);
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount } = await import("svelte");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { pr } = await import("#lib/stores/pr.svelte.ts");
const { default: PrTab } = await import("./PrTab.svelte");
const { default: CreatePrDialog } = await import("./CreatePrDialog.svelte");

beforeAll(() => {
	root = mkdtempSync(join(tmpdir(), "atlas-prtab-"));
	globalConfig = join(root, "global.gitconfig");
	writeFileSync(globalConfig, "[user]\n\tname = Ada\n\temail = ada@example.com\n");
});
afterAll(() => rmSync(root, { recursive: true, force: true }));

let n = 0;
let done;
let toasts = [];
toast.error = (message) => toasts.push(message);
beforeEach(() => {
	toasts = [];
	ghCalls = [];
	held = {};
	picker = 0;
	pr.createFor = null;
	gh = { auth: { code: 0, stdout: "", stderr: "" }, view: fixture("view-no-pr") };
	dir = join(root, `d${n++}`);
	mkdirSync(dir);
	ws.doc.worktrees = [{ id: "wt", repoId: "wt", path: dir, name: "w", isMain: true }];
});
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});

const text = () => document.body.textContent.replace(/\s+/g, " ");
const button = (label) =>
	[...document.body.querySelectorAll("button")].find((b) => b.textContent.trim() === label);
const until = async (cond, what) => {
	for (let i = 0; i < 400; i++) {
		flushSync();
		if (cond()) return;
		await new Promise((r) => setTimeout(r, 10));
	}
	throw new Error(`timed out waiting for ${what}\n${text()}`);
};
async function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(PrTab, { target, props: { worktreeId: "wt", focused: true } }));
	done = () => unmount(app);
}
const repo = ({ commits = true, remote, branch = "main" } = {}) => {
	git(["init", "-q", "-b", branch]);
	if (commits) git(["commit", "-q", "--allow-empty", "-m", "init"]);
	if (remote) git(["remote", "add", "origin", remote]);
};
const GITHUB = "https://github.com/codeatlasdev/atlas.git";
/** Everything the tab must NOT offer when there can be no pull request. */
const noCreate = () => {
	expect(button("Create pull request")).toBeUndefined();
	expect(text()).not.toContain("No pull request for this branch");
};

test("a folder that is not a repository says so and offers Initialize repository, not Create pull request", async () => {
	await open();
	await until(() => text().includes("This folder is not a git repository"), "the not-a-repository state");
	noCreate();
	expect(button("Initialize repository")).toBeDefined();
	expect(ghCalls).toEqual([]); // git already explains it: gh is not asked
	expect(toasts).toEqual([]);

	button("Initialize repository").click();
	await until(() => text().includes("No commits yet"), "the next state after git init");
	expect(git(["rev-parse", "--git-dir"]).code).toBe(0);
});

test("a repository with no commits says so; there is nothing to create yet", async () => {
	repo({ commits: false, remote: GITHUB });
	await open();
	await until(() => text().includes("No commits yet"), "the state");
	noCreate();
	expect(ghCalls).toEqual([]);
});

test("a repository with no remote offers Add a remote, and adding one moves on to the next state", async () => {
	repo();
	await open();
	await until(() => text().includes("This repository has no remote"), "the state");
	noCreate();
	expect(ghCalls).toEqual([]);
	// The dialog is the app's own prompt; answer it as the user would.
	const { ask } = await import("#lib/stores/ask.svelte.ts");
	button("Add a remote").click();
	await until(() => ask.current, "the address prompt");
	ask.current.resolve("https://github.com/codeatlasdev/atlas.git");
	ask.current = null;
	await until(
		() => git(["remote", "-v"]).stdout.includes("github.com/codeatlasdev/atlas.git"),
		"git remote add",
	);
	await until(
		() => text().includes("is the default branch") || text().includes("You are on main"),
		"the next state",
	);
});

test("a remote that is not on GitHub says which one and asks gh nothing", async () => {
	repo({ remote: "git@gitlab.com:team/app.git" });
	await open();
	await until(() => text().includes("The remote is not on GitHub"), "the state");
	expect(text()).toContain("git@gitlab.com:team/app.git");
	noCreate();
	expect(ghCalls).toEqual([]);
});

test("a host gh does not know (GitHub Enterprise, or not GitHub) is told apart by gh itself", async () => {
	repo({ remote: "https://git.corp.example/team/app.git" });
	gh.view = fixture("view-ghe-host");
	await open();
	await until(() => text().includes("The remote is not on GitHub"), "the state");
	noCreate();
});

test("gh not installed offers Install GitHub CLI", async () => {
	repo({ remote: GITHUB });
	gh.auth = "missing";
	await open();
	await until(() => text().includes("GitHub CLI is not installed"), "the state");
	expect(button("Install GitHub CLI")).toBeDefined();
	noCreate();
});

test("gh not signed in offers Sign in to GitHub (gh auth login in a terminal)", async () => {
	repo({ remote: GITHUB });
	gh.auth = fixture("auth-signed-out");
	let opened;
	const real = ws.newTerminal;
	ws.newTerminal = async (id, o) => void (opened = { id, ...o });
	try {
		await open();
		await until(() => text().includes("Sign in to GitHub"), "the state");
		noCreate();
		button("Sign in to GitHub").click();
		expect(opened).toMatchObject({ id: "wt", argv: ["gh", "auth", "login"] });
	} finally {
		ws.newTerminal = real;
	}
});

test("on the default branch it says so and offers to create a branch", async () => {
	repo({ remote: GITHUB });
	await open();
	await until(() => text().includes("You are on main, the default branch"), "the state");
	noCreate();
	button("Create branch").click();
	expect(picker).toBe(1);
});

test("a branch that was never pushed offers Push branch, which pushes it and moves on to Create pull request", async () => {
	const bare = join(root, `bare${n++}`);
	mkdirSync(bare);
	git(["init", "-q", "--bare"], bare);
	repo({ remote: bare });
	git(["switch", "-q", "-c", "feat/x"]);
	await open();
	await until(() => text().includes("feat/x is not pushed yet"), "the state");
	noCreate();
	button("Push branch").click();
	await until(() => button("Create pull request"), "Create pull request once the branch is pushed");
	expect(git(["rev-parse", "--abbrev-ref", "@{u}"], dir).stdout.trim()).toBe("origin/feat/x");
	expect(git(["rev-parse", "refs/heads/feat/x"], bare).code).toBe(0);
	expect(text()).toContain("No pull request for this branch");
	button("Create pull request").click();
	expect(pr.createFor).toBe("wt");
});

test("a failed push is a sentence with Details, never git's wall of text", async () => {
	repo({ remote: join(root, "nowhere") });
	git(["switch", "-q", "-c", "feat/y"]);
	await open();
	await until(() => text().includes("feat/y is not pushed yet"), "the state");
	button("Push branch").click();
	await until(() => toasts.length, "the error toast");
	expect(toasts[0]).toBe(
		"Git could not reach the remote or sign in to it. Check the address and your credentials.",
	);
});

test("a pull request shows its title, state, checks, review state and a link to GitHub", async () => {
	repo({ remote: GITHUB, branch: "ci/refuse-placeholder-identities" });
	gh.view = fixture("pr-view-open");
	gh.checks = fixture("pr-checks");
	await open();
	await until(() => text().includes("#497"), "the PR");
	expect(text()).toContain("the Signed-off-by check refuses placeholder identities");
	expect(text()).toContain(m.git_github_pr_merged());
	expect(text()).toContain(m.git_github_review_required());
	expect(text()).toMatch(
		new RegExp(
			`(${m.git_github_checks_chip_ok()}|${m.git_github_checks_chip_failed()}|${m.git_github_checks_chip_pending()})`,
		),
	);
	expect(document.body.querySelector('button[title="Open on GitHub"]')).not.toBeNull();
	expect(text()).toContain("Checks");
	noCreate();
});

const ok = { code: 0, stdout: "", stderr: "" };
const offline = { code: 1, stdout: "", stderr: "error connecting to api.github.com" };
/** An open draft pull request, from the recorded one. */
function openPr() {
	repo({ remote: GITHUB, branch: "ci/refuse-placeholder-identities" });
	const r = fixture("pr-view-open");
	gh.view = { ...r, stdout: JSON.stringify({ ...JSON.parse(r.stdout), state: "OPEN", isDraft: true }) };
	gh.checks = fixture("pr-checks");
}
const comment = () => document.body.querySelector(".reply textarea");
const commentButton = () => document.body.querySelector(".reply button");
const type = (el, value) => {
	el.value = value;
	el.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};
const hold = (cmd) => {
	const h = Promise.withResolvers();
	held[cmd] = h.promise;
	return h.resolve;
};
const calls = (c) => ghCalls.filter((x) => x === c).length;

test("a comment gh refuses stays in the box, also after closing the tab; a slow one is posted once", async () => {
	openPr();
	gh.comment = offline;
	await open();
	await until(() => comment(), "the PR");
	type(comment(), "please look at this");
	const release = hold("comment");
	commentButton().click();
	flushSync();
	commentButton().click();
	expect(commentButton().disabled).toBe(true);
	release();
	await until(() => toasts.length, "the failure");
	expect(calls("pr comment")).toBe(1);
	expect(comment().value).toBe("please look at this");
	done();
	document.body.innerHTML = "";
	await open();
	await until(() => comment()?.value === "please look at this", "the reply after reopening");
	gh.comment = ok;
	await until(() => !commentButton().disabled, "the button");
	commentButton().click();
	await until(() => comment().value === "", "the box to empty once posted");
});

test("Mark ready answers at once and cannot be pressed again while it runs", async () => {
	openPr();
	gh.ready = ok;
	await open();
	await until(() => button("Mark ready"), "the PR");
	const release = hold("ready");
	button("Mark ready").click();
	flushSync();
	expect(button("Mark ready").disabled).toBe(true);
	button("Mark ready").click();
	release();
	await until(() => !button("Mark ready")?.disabled, "the end");
	expect(calls("pr ready")).toBe(1);
});

test("offline, a known PR stays with a banner, and the refresh button shows it is working", async () => {
	openPr();
	await open();
	await until(() => text().includes("#497"), "the PR");
	const refresh = () => document.body.querySelector('button[title="Refresh"]');
	await until(() => !refresh().disabled, "the first load");
	gh.view = offline;
	const release = hold("view");
	refresh().click();
	flushSync();
	expect(refresh().disabled).toBe(true);
	release();
	await until(() => text().includes("error connecting to api.github.com"), "the banner");
	expect(text()).toContain("#497");
});

test("failing `gh pr checks` is not 'No checks', and the checks already shown stay", async () => {
	openPr();
	const recorded = gh.checks;
	gh.checks = offline;
	await open();
	await until(() => text().includes("Could not read the checks"), "the error");
	expect(text()).not.toContain("No checks.");
	const refresh = () => document.body.querySelector('button[title="Refresh"]');
	const names = () => [...document.body.querySelectorAll(".check")].map((c) => c.textContent);
	gh.checks = recorded;
	await until(() => !refresh().disabled, "idle");
	refresh().click();
	await until(() => names().length, "the checks");
	const shown = names();
	gh.checks = offline;
	await until(() => !refresh().disabled, "idle");
	refresh().click();
	await until(() => text().includes("Could not read the checks"), "the error again");
	expect(names()).toEqual(shown);
});

test("a branch with no checks at all says so", async () => {
	openPr();
	gh.checks = { code: 1, stdout: "", stderr: "no checks reported on the 'ci/x' branch" };
	await open();
	await until(() => text().includes("No checks."), "the empty state");
	expect(text()).not.toContain("Could not read the checks");
});

test("a failed Create pull request keeps the dialog and what was typed, and can be tried again", async () => {
	const bare = join(root, `bare${n++}`);
	mkdirSync(bare);
	git(["init", "-q", "--bare"], bare);
	repo({ remote: bare });
	git(["push", "-q", "-u", "origin", "main"]);
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(CreatePrDialog, { target }));
	done = () => unmount(app);
	pr.openCreate("wt");
	const title = () => document.body.querySelector("input");
	const description = () => document.body.querySelector("textarea");
	await until(() => title(), "the dialog");
	type(title(), "My title");
	type(description(), "A long description");
	// The program cannot even start: the host call rejects.
	gh.create = "missing";
	await until(() => !button("Create").disabled, "Create");
	button("Create").click();
	await until(() => toasts.length === 1 && !button("Create")?.disabled, "the first failure");
	expect(title().value).toBe("My title");
	// Closing and reopening keeps it too.
	button("Cancel").click();
	await until(() => !title(), "closed");
	pr.openCreate("wt");
	await until(() => title(), "reopened");
	expect(title().value).toBe("My title");
	expect(description().value).toBe("A long description");
	gh.create = { code: 0, stdout: "https://github.com/o/r/pull/7\n", stderr: "" };
	button("Create").click();
	await until(() => pr.createFor === null, "the dialog to close on success");
	pr.openCreate("wt");
	await until(() => title(), "a fresh dialog");
	expect(title().value).toBe("");
});

// Regression: an unsubmitted review has no `submittedAt`, and sorting the timeline threw on it, killing the tab. Two
// checks with one name and link (two workflows) threw `each_key_duplicate`.
test("a pending review is not in the timeline, and two checks of one name both show", async () => {
	openPr();
	const view = JSON.parse(gh.view.stdout);
	view.reviews = [
		{ author: { login: "me" }, state: "PENDING", body: "not sent yet", submittedAt: null },
		{ author: { login: "ana" }, state: "APPROVED", body: "ship it", submittedAt: "2026-01-02T00:00:00Z" },
	];
	view.comments = [{ author: { login: "bo" }, body: "a comment", createdAt: "2026-01-01T00:00:00Z" }];
	gh.view = { ...gh.view, stdout: JSON.stringify(view) };
	const check = { name: "test", link: "", description: "" };
	gh.checks = {
		code: 1,
		stderr: "",
		stdout: JSON.stringify([
			{ ...check, state: "SUCCESS", workflow: "a" },
			{ ...check, state: "FAILURE", workflow: "b" },
			{ ...check, state: "SUCCESS", workflow: "b" },
		]),
	};
	await open();
	await until(() => text().includes("ship it") && text().includes("a comment"), "the timeline");
	expect(text()).not.toContain("not sent yet");
	// The same workflow twice is one row, and the failure wins; another workflow is its own row.
	await until(() => document.body.querySelectorAll(".checks .check").length === 2, "the two checks");
	expect(button("Fix broken checks")).toBeDefined();
});

test("only a failed check can be pressed: it has a log to show", async () => {
	openPr();
	const check = { workflow: "ci", link: "", description: "" };
	gh.checks = {
		code: 1,
		stderr: "",
		stdout: JSON.stringify([
			{ ...check, name: "lint", state: "SUCCESS" },
			{ ...check, name: "test", state: "FAILURE" },
		]),
	};
	await open();
	await until(() => document.body.querySelectorAll(".checks .check").length === 2, "the two checks");
	const pressable = [...document.body.querySelectorAll(".checks button.check")].map((c) => c.textContent);
	expect(pressable).toHaveLength(1);
	expect(pressable[0]).toContain("test");
});
