// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { stubLayout } from "../../../test/viewport.ts";
import { afterAll, afterEach, beforeAll, beforeEach, expect, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";

// Incidents (first-user pass, shots 23 and 26):
//  - a user with no git identity pressed Commit and was shown git's raw "Author identity unknown *** Please tell me
//    who you are" instead of being asked for a name and an e-mail;
//  - that commit error stayed on screen after the state it described was gone (next to "Stage all").
// The real component and stores run against REAL git in throwaway repositories (HOME and the global config isolated, so
// nothing reads or writes the developer's identity): the mocked IPC only forwards `git_run`/`git_status` to the git
// binary, as hostd does. `useConfigOnly` makes "no identity" the same answer on every machine.
let root;
let globalConfig;
let repo = "";
let gh = null;
const decoder = new TextDecoder();

const env = () => ({
	PATH: process.env.PATH,
	HOME: root,
	GIT_CONFIG_GLOBAL: globalConfig,
	GIT_CONFIG_NOSYSTEM: "1",
	GIT_TERMINAL_PROMPT: "0",
});
const git = (args, stdin) => {
	const p = Bun.spawnSync(["git", "-C", repo, ...args], {
		env: env(),
		stdin: stdin === undefined ? "ignore" : new TextEncoder().encode(stdin),
	});
	return {
		code: p.exitCode,
		stdout: decoder.decode(p.stdout),
		stderr: decoder.decode(p.stderr),
	};
};

// What hostd's `git_status` rejects with outside a repository: the host's `git <args>: <stderr>`, git's real stderr.
const STATUS_ARGS = [
	"status",
	"--porcelain=v2",
	"-z",
	"--branch",
	"--ignored=matching",
	"--untracked-files=all",
];
/** While set, `git_status` does not answer. */
let held;
/** While set, the host has not answered: `git_status` rejects as hostd's deadline does. */
let silent;
/** While set, `git_status` rejects with it (an index git cannot read, a lock). */
let broken;
/** While set, a `git commit` does not finish. */
let heldCommit;
let commits = 0;
/** The provider of AI commit messages, and the page's `commit-msg://` listener. */
let provider = "none";
let commitListener;
/** The page's `host://silent` listeners: the test plays the shell. */
let silentListeners = [];
function status() {
	const probe = git(STATUS_ARGS);
	if (probe.code !== 0) throw `git ${STATUS_ARGS.join(" ")}: ${probe.stderr.trim()}`;
	const out = git(["status", "--porcelain=v1", "--branch", "--untracked-files=all"])
		.stdout.split("\n")
		.filter(Boolean);
	const branch = (out.shift() ?? "").replace(/^## (No commits yet on )?/, "").split("...")[0] || "main";
	const entries = out.map((l) => ({
		x: l[0],
		y: l[1],
		path: l.slice(3),
		conflict: l.startsWith("UU"),
	}));
	return {
		branch,
		upstream: null,
		ab: null,
		base: "HEAD",
		vs_base: null,
		entries,
		operation: existsSync(join(repo, ".git", "MERGE_HEAD")) ? "merge" : null,
	};
}

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (cmd, args) => {
		switch (cmd) {
			case "git_run":
				if (args.args[0] === "commit") {
					commits++;
					if (heldCommit) await heldCommit;
				}
				return git(args.args, args.stdin ?? undefined);
			case "git_status":
				if (held) await held;
				if (silent) throw "hostd did not answer `exec` within 10s";
				if (broken) throw broken;
				return status();
			case "host_silent":
				return silent ? ["local"] : [];
			case "gh_identity":
				return gh;
			case "commit_msg_provider":
				return { state: provider };
			case "commit_msg_generate":
				return "r1";
			default:
				return null;
		}
	},
}));
tauriMock("@tauri-apps/api/event", () => ({
	listen: async (name, handler) => {
		if (name === "host://silent") silentListeners.push(handler);
		if (name.startsWith("commit-msg://")) commitListener = handler;
		return () => {};
	},
}));
tauriMock("@tauri-apps/api/window", () => ({ getCurrentWindow: () => ({}) }));
// Other suites replace "#lib/api.ts" (and the status feed built on it) for the whole run: this one needs the real
// `git` calls over the mocked IPC above, so it puts the real module back, as a private instance.
const realApi = await import("../api.ts?real");
await mockModule("#lib/api.ts", () => realApi);
const { createGitStatusFeed } = await import("#lib/stores/gitStatusFeed.ts");
await mockModule("#lib/stores/gitStatus.ts", () => ({
	gitStatus: createGitStatusFeed({
		fetch: realApi.git.status,
		listen: async () => () => {},
		delay: 20,
		maxWait: 200,
		now: () => Date.now(),
		setTimeout: (fn, ms) => window.setTimeout(fn, ms),
		clearTimeout: (id) => window.clearTimeout(id),
	}),
}));
await (
	await import("../../../test/uiKit.ts")
).useRealKit(
	"Button",
	"Spinner",
	"TextArea",
	"EmptyState",
	"DropdownMenu",
	"DropdownMenu/DropdownMenuItem",
	"DropdownMenu/DropdownMenuSeparator",
	"RadioGroup",
);
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, tick, unmount } = await import("svelte");
const { gitStatus } = await import("#lib/stores/gitStatus.ts");
const { ws } = await import("#lib/stores/workspace.svelte.ts");
const { emptyDoc } = await import("#lib/stores/workspaceTypes.ts");
const { default: SourceControl } = await import("./SourceControl.svelte");

// The identity form's "all repositories" choice writes `git config --global`: it must land in the isolated
// GIT_CONFIG_GLOBAL above, never in the developer's real config.
const realConfigs = [
	join(homedir(), ".gitconfig"),
	join(process.env.XDG_CONFIG_HOME || join(homedir(), ".config"), "git", "config"),
];
const snapshot = () => realConfigs.map((p) => (existsSync(p) ? readFileSync(p, "utf8") : null));
let before;

beforeAll(() => {
	before = snapshot();
	root = mkdtempSync(join(tmpdir(), "atlas-scm-"));
	globalConfig = join(root, "global.gitconfig");
});
afterAll(() => rmSync(root, { recursive: true, force: true }));

let n = 0;
let done;
let toasts = [];
toast.error = (message, o) => toasts.push({ message, ...(typeof o === "object" ? o : {}) });
beforeEach(() => {
	toasts = [];
	writeFileSync(globalConfig, "[user]\n\tuseConfigOnly = true\n");
	gh = null;
	provider = "none";
	commits = 0;
	ws.doc = emptyDoc();
	repo = join(root, `repo${n++}`);
	Bun.spawnSync(["git", "init", "-q", "-b", "main", repo], { env: env() });
	writeFileSync(join(repo, "f.txt"), "hello\n");
});
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});

const until = async (cond, what) => {
	for (let i = 0; i < 400; i++) {
		flushSync();
		if (cond()) return;
		await new Promise((r) => setTimeout(r, 10));
	}
	throw new Error(`timed out waiting for ${what}\n${document.body.textContent}`);
};
const text = () => document.body.textContent.replace(/\s+/g, " ");
const button = (label) =>
	[...document.body.querySelectorAll("button")].find((b) => b.textContent.trim() === label);
const field = (label) =>
	[...document.body.querySelectorAll("label")]
		.find((l) => l.textContent.trim().startsWith(label))
		?.querySelector("input");
const type = (input, value) => {
	input.value = value;
	input.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
};
const click = (el) => {
	el.click();
	flushSync();
};

async function open() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	await until(() => button("Stage all"), "the status to load");
	return target;
}

/** Stage everything through the panel and type a commit message. */
async function readyToCommit(message = "first commit") {
	await open();
	click(button("Stage all"));
	await until(() => button("Commit"), "files to be staged");
	type(document.body.querySelector("textarea"), message);
}

// Seen on screen: the conflicted row's "!" had the class of the operation banner, which gave a one-letter cell the
// banner's tinted box and padding.
test("a conflicted file's status letter does not take the styles of the merge banner", async () => {
	const g = (...a) =>
		Bun.spawnSync(["git", "-C", repo, "-c", "user.name=T", "-c", "user.email=t@example.com", ...a], {
			env: env(),
		});
	g("add", "-A");
	g("commit", "-qm", "base");
	g("checkout", "-qb", "other");
	writeFileSync(join(repo, "f.txt"), "theirs\n");
	g("commit", "-qam", "theirs");
	g("checkout", "-q", "main");
	writeFileSync(join(repo, "f.txt"), "ours\n");
	g("commit", "-qam", "ours");
	g("merge", "other");
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	await until(
		() => target.querySelector(".entry .code") && target.querySelector(".row-btns"),
		"the conflict",
	);
	const code = target.querySelector(".entry .code");
	expect(code.textContent).toBe("!");
	const banner = button("Abort").closest(".row-btns").parentElement;
	const shared = [...banner.classList].filter((c) => !c.startsWith("svelte-") && code.classList.contains(c));
	expect(shared).toEqual([]);
});

// A clean tree left the panel blank under its buttons: nothing said whether there was nothing or nothing had loaded.
test("a clean tree says there are no changes, and stops saying it when a file changes", async () => {
	const g = (...a) =>
		Bun.spawnSync(["git", "-C", repo, "-c", "user.name=T", "-c", "user.email=t@example.com", ...a], {
			env: env(),
		});
	g("add", "-A");
	g("commit", "-qm", "base");
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	await until(() => text().includes("No changes"), "the empty state");
	writeFileSync(join(repo, "f.txt"), "edited\n");
	await gitStatus.refresh("wt");
	await until(() => !text().includes("No changes"), "the change to replace the empty state");
});

// With the terminal host not answering, the panel offered "Push" for a tree it had not read.
test("until git has answered, no primary action is offered", async () => {
	const answer = Promise.withResolvers();
	held = answer.promise;
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	try {
		await until(() => button("Push"), "the panel");
		expect(button("Push").disabled).toBe(true);
	} finally {
		held = undefined;
		answer.resolve();
	}
	await until(() => button("Stage all")?.disabled === false, "the status");
});

test("Commit with no identity asks for one instead of showing git's wall of text, then commits with it", async () => {
	gh = { name: "Octo Cat", email: "1+octo@users.noreply.github.com" };
	await readyToCommit();
	click(button("Commit"));
	await until(() => field("Name"), "the identity form");
	expect(text()).not.toContain("Author identity unknown");
	expect(text()).not.toContain("Please tell me who you are");
	// Prefilled from the signed-in GitHub account; the commit has not happened yet.
	expect(field("Name").value).toBe("Octo Cat");
	expect(field("E-mail").value).toBe("1+octo@users.noreply.github.com");
	expect(git(["rev-parse", "--verify", "HEAD"]).code).not.toBe(0);

	type(field("Name"), "Ada Lovelace");
	type(field("E-mail"), "ada@example.com");
	click(button("Save & commit"));
	await until(() => git(["rev-parse", "--verify", "HEAD"]).code === 0, "the retried commit");
	expect(git(["log", "-1", "--format=%an <%ae>%n%s"]).stdout).toBe(
		"Ada Lovelace <ada@example.com>\nfirst commit\n",
	);
	// Global by default: a second repository is fixed too.
	expect(git(["config", "--global", "--get", "user.email"]).stdout.trim()).toBe("ada@example.com");
	await until(() => !field("Name"), "the form to close");
	expect(document.body.querySelector("textarea").value).toBe("");
	expect(text()).not.toContain("identity");
});

test("choosing 'this repository only' writes the repository's config and leaves the global one alone", async () => {
	await readyToCommit();
	click(button("Commit"));
	await until(() => field("Name"), "the identity form");
	type(field("Name"), "Grace Hopper");
	type(field("E-mail"), "grace@example.com");
	const radios = [...document.body.querySelectorAll('input[type="radio"]')];
	click(radios.find((r) => r.value === "local"));
	click(button("Save & commit"));
	await until(() => git(["rev-parse", "--verify", "HEAD"]).code === 0, "the retried commit");
	expect(git(["config", "--local", "--get", "user.email"]).stdout.trim()).toBe("grace@example.com");
	expect(git(["config", "--global", "--get", "user.email"]).code).not.toBe(0);
});

test("a name git already has is kept in the form, and gh is not asked for it", async () => {
	git(["config", "user.name", "Already Set"]);
	gh = { name: "Octo Cat", email: "octo@example.com" };
	await readyToCommit();
	click(button("Commit"));
	await until(() => field("Name"), "the identity form");
	await until(() => field("E-mail").value !== "", "the e-mail prefill");
	expect(field("Name").value).toBe("Already Set");
	expect(field("E-mail").value).toBe("octo@example.com");
});

test("an invalid e-mail is explained in the form and nothing is written or committed", async () => {
	await readyToCommit();
	click(button("Commit"));
	await until(() => field("Name"), "the identity form");
	type(field("Name"), "Ada");
	type(field("E-mail"), "not-an-email");
	click(button("Save & commit"));
	await until(() => text().includes("e-mail address like you@example.com"), "the inline error");
	expect(field("Name")).not.toBeNull();
	expect(git(["config", "--global", "--get", "user.name"]).code).not.toBe(0);
	expect(git(["rev-parse", "--verify", "HEAD"]).code).not.toBe(0);
});

test("Cancel closes the form and keeps the message for later", async () => {
	await readyToCommit("keep me");
	click(button("Commit"));
	await until(() => field("Name"), "the identity form");
	click(button("Cancel"));
	await until(() => !field("Name"), "the form to close");
	expect(document.body.querySelector("textarea").value).toBe("keep me");
});

function failingHook() {
	const hook = join(repo, ".git", "hooks", "pre-commit");
	writeFileSync(hook, "#!/bin/sh\necho 'hook says no' >&2\nexit 1\n");
	chmodSync(hook, 0o755);
	return hook;
}

test("a commit error goes away when the message is edited: it described the old message", async () => {
	git(["config", "user.name", "Ada"]);
	git(["config", "user.email", "ada@example.com"]);
	failingHook();
	await readyToCommit();
	click(button("Commit"));
	await until(() => text().includes("hook says no"), "the commit error");
	type(document.body.querySelector("textarea"), "first commit, reworded");
	await until(() => !text().includes("hook says no"), "the stale error to clear");
});

test("a commit error goes away when the staged set changes under it (committed or unstaged elsewhere)", async () => {
	git(["config", "user.name", "Ada"]);
	git(["config", "user.email", "ada@example.com"]);
	const hook = failingHook();
	await readyToCommit();
	click(button("Commit"));
	await until(() => text().includes("hook says no"), "the commit error");
	// Fixed in a terminal: the hook is gone and the commit happens outside the panel.
	rmSync(hook);
	expect(git(["commit", "-m", "from the terminal"]).code).toBe(0);
	await gitStatus.refresh("wt");
	await until(() => !text().includes("hook says no"), "the stale error to clear");
	// What is left is the next step, not a failure.
	expect(button("Commit")).toBeUndefined();
});

test("a failed push is not a commit error: editing the message leaves it on screen", async () => {
	git(["config", "user.name", "Ada"]);
	git(["config", "user.email", "ada@example.com"]);
	git(["add", "f.txt"]);
	git(["commit", "-m", "init"]);
	await open2();
	click(button("Push"));
	await until(
		() => /no configured push destination|No configured push destination/.test(text()),
		"the push error",
	);
	type(document.body.querySelector("textarea"), "something");
	await tick();
	flushSync();
	expect(text()).toMatch(/push destination/i);
});

async function open2() {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	await until(() => button("Push"), "the status to load");
}

test("a later successful commit leaves no error behind", async () => {
	git(["config", "user.name", "Ada"]);
	git(["config", "user.email", "ada@example.com"]);
	const hook = failingHook();
	await readyToCommit();
	click(button("Commit"));
	await until(() => text().includes("hook says no"), "the commit error");
	rmSync(hook);
	click(button("Commit"));
	await until(() => git(["rev-parse", "--verify", "HEAD"]).code === 0, "the commit");
	await until(() => !text().includes("hook says no"), "the error to clear");
});

// Regression #308: every change was a row in the DOM (a `git checkout` of another branch, `npm install` outside
// .gitignore: thousands). The groups and their entries are one windowed list; arrow keys, Home and End move between
// entries by index, so rows that are not in the DOM are still reachable from the keyboard.
async function openWithManyChanges(n) {
	mkdirSync(join(repo, "u"));
	for (let i = 0; i < n; i++) writeFileSync(join(repo, "u", `f${String(i).padStart(4, "0")}.txt`), "x\n");
	return open();
}
/** The focused entry's text ("" when focus is anywhere else: `document.body.textContent` is the whole page). */
const focusedEntry = () =>
	document.activeElement?.classList.contains("entry") ? document.activeElement.textContent : "";
const entries = () => [...document.body.querySelectorAll(".entry")];
const press = (el, key) => {
	el.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
	flushSync();
};

test("1500 untracked files keep fewer than 150 rows in the DOM and the group still counts them all", async () => {
	const restore = stubLayout(440, 22);
	try {
		await openWithManyChanges(1500);
		expect(entries().length).toBeGreaterThan(5);
		expect(entries().length).toBeLessThan(150);
		expect(text()).toContain("Untracked 1501"); // f.txt too
	} finally {
		restore();
	}
});

test("End reaches the last entry, which was not rendered, and Home comes back to the first", async () => {
	const restore = stubLayout(440, 22);
	try {
		await openWithManyChanges(1500);
		const first = entries()[0];
		first.focus();
		press(first, "End");
		await until(() => focusedEntry().includes("f1499.txt"), "the last entry to be focused");
		expect(entries().length).toBeLessThan(150);
		press(document.activeElement, "Home");
		await until(() => focusedEntry().includes("f.txt"), "the first entry to be focused");
		press(document.activeElement, "ArrowDown");
		await until(() => focusedEntry().includes("f0000.txt"), "the next entry");
	} finally {
		restore();
	}
});

// Regression (#505): in a folder that is not a git repository (~/.omp) Source Control still offered its actions and
// raised git's whole usage text as an error toast.
test("a folder that is not a git repository says so and offers Initialize repository instead of git actions", async () => {
	repo = join(root, `plain${n++}`);
	mkdirSync(repo);
	writeFileSync(join(repo, "f.txt"), "hello\n");
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	await until(() => text().includes("This folder is not a git repository"), "the not-a-repository state");
	for (const label of ["Stage all", "Commit", "Push", "PR", "Generate"])
		expect(button(label)).toBeUndefined();
	expect(document.body.querySelector("textarea")).toBeNull();
	// Not one toast, and above all never git's usage text.
	expect(toasts).toEqual([]);
	expect(text()).not.toContain("--no-index");
	expect(text()).not.toContain("usage:");

	click(button("Initialize repository"));
	await until(() => git(["rev-parse", "--git-dir"]).code === 0, "git init");
	await until(() => button("Stage all"), "the panel of the new repository");
	expect(text()).not.toContain("not a git repository");
	expect(toasts).toEqual([]);
});

test("a git failure that reaches a toast is a sentence, with git's own output under Details", async () => {
	repo = join(root, `plain${n++}`);
	mkdirSync(repo);
	const { gitToast } = await import("#lib/gitToast.ts");
	gitToast(git(["diff", "--no-color", "-U3", "--no-ext-diff"]).stderr);
	expect(toasts).toHaveLength(1);
	expect(toasts[0].message).toBe("This folder is not a git repository.");
	expect(toasts[0].action.label).toBe("Details");
});

test("a failed push says why in a sentence and keeps git's output for Fix with AI and Details", async () => {
	git(["config", "user.name", "Ada"]);
	git(["config", "user.email", "ada@example.com"]);
	git(["add", "f.txt"]);
	git(["commit", "-m", "init"]);
	await open2();
	click(button("Push"));
	await until(() => text().includes("This repository has no remote"), "the push explanation");
	const raw = document.body.querySelector(".failure details");
	expect(raw.textContent).toContain("No configured push destination");
	expect(document.body.querySelector(".failure").textContent).toContain("Fix with AI");
});

test("the developer's own global git config is exactly as these tests found it", () => {
	expect(snapshot()).toEqual(before);
	expect(readFileSync(globalConfig, "utf8")).toContain("useConfigOnly");
});

// #1447: while the terminal host did not answer, the panel showed only "…" for the branch.
test("a host that does not answer is said where the branch goes, until it answers", async () => {
	silent = true;
	silentListeners = [];
	try {
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
		done = () => (unmount(app), gitStatus.refresh("wt"));
		await until(() => text().includes("The terminal host is not answering"), "the silent host to be said");
		expect(toasts).toEqual([]);
		silent = false;
		for (const h of silentListeners) h({ payload: [] });
		await until(() => text().includes("main"), "the branch once the host answers");
		expect(text()).not.toContain("not answering");
	} finally {
		silent = false;
	}
});

const box = () => document.body.querySelector("textarea");
/** Another left-panel tab destroys the panel; coming back mounts a new one. */
async function switchTabAndBack() {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(SourceControl, { target, props: { worktreeId: "wt" } }));
	done = () => (unmount(app), gitStatus.refresh("wt"));
	await until(() => box(), "the panel again");
}
const identity = () => {
	git(["config", "user.name", "Ada"]);
	git(["config", "user.email", "ada@example.com"]);
};

test("the typed commit message survives another tab and a restart, and goes once the commit succeeds", async () => {
	identity();
	await readyToCommit("half a sentence");
	await switchTabAndBack();
	expect(box().value).toBe("half a sentence");
	// A restart: the workspace file is all that is left.
	ws.doc = JSON.parse(JSON.stringify(ws.doc));
	await switchTabAndBack();
	expect(box().value).toBe("half a sentence");
	await until(() => button("Commit"), "the status");
	click(button("Commit"));
	await until(() => git(["rev-parse", "--verify", "HEAD"]).code === 0 && box().value === "", "the commit");
	await switchTabAndBack();
	expect(box().value).toBe("");
});

test("a message the AI finishes while the panel is away is in the box on return", async () => {
	provider = "ready";
	await open();
	await until(() => button("Generate"), "the button");
	click(button("Generate"));
	await until(() => commitListener, "the stream");
	done();
	done = undefined;
	document.body.innerHTML = "";
	commitListener({
		payload: {
			kind: "done",
			request: "r1",
			message: "feat: written while away",
		},
	});
	await switchTabAndBack();
	expect(box().value).toBe("feat: written while away");
});

test("a failed status refresh keeps the change list and says why; a repository that is gone says so", async () => {
	await open();
	broken = "git status: fatal: unable to read index";
	try {
		await gitStatus.refresh("wt");
		await until(() => text().includes("unable to read index"), "the error");
		expect(text()).toContain("f.txt");
		expect(document.body.querySelector(".branch").textContent).toBe("main");
		expect(button("Stage all").disabled).toBe(false);
	} finally {
		broken = undefined;
	}
	await gitStatus.refresh("wt");
	await until(() => !text().includes("unable to read index"), "the error to clear");
	rmSync(join(repo, ".git"), { recursive: true, force: true });
	await gitStatus.refresh("wt");
	await until(() => text().includes("This folder is not a git repository"), "the not-a-repository state");
});

test("Cmd+Enter twice commits once, and nothing else runs git meanwhile, also after another tab", async () => {
	identity();
	await readyToCommit();
	const held = Promise.withResolvers();
	heldCommit = held.promise;
	try {
		const enter = () =>
			box().dispatchEvent(
				new KeyboardEvent("keydown", {
					key: "Enter",
					metaKey: true,
					ctrlKey: true,
					bubbles: true,
				}),
			);
		enter();
		enter();
		await until(() => commits > 0, "the commit to start");
		await switchTabAndBack();
		await until(() => button("Commit"), "the status");
		expect(button("Commit").disabled).toBe(true);
		expect(document.body.querySelector('button[title="Unstage"]').disabled).toBe(true);
		enter();
		await tick();
		expect(commits).toBe(1);
	} finally {
		heldCommit = undefined;
		held.resolve();
	}
	await until(() => box().value === "" && !document.body.querySelector('button[title="Unstage"]'), "the end");
});

test("right-click on a changed file offers the row's own actions, and Stage stages it", async () => {
	const target = await open();
	const row = () => target.querySelector(".entry");
	const items = () => [...document.querySelectorAll("[role=menu][data-state=open] [role=menuitem]")];
	row().dispatchEvent(new MouseEvent("contextmenu", { bubbles: true, cancelable: true }));
	await until(() => items().length, "the file's menu");
	expect(items().map((i) => i.textContent.trim())).toEqual(["Open", "Stage", "Discard"]);
	click(items()[1]);
	await until(
		() => git(["diff", "--cached", "--name-only"]).stdout.trim() === "f.txt",
		"the file to be staged",
	);
});
