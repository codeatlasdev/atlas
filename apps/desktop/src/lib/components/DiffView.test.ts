// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, test } from "bun:test";
import { mockModule } from "../../../test/mockModule.ts";
import { tauriMock } from "../../../test/tauri.ts";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { prefsMock } from "../../../test/prefsMock.ts";
import { stubLayout } from "../../../test/viewport.ts";

// Incident (space switch froze the page): a space switch changes `focused`, and TabGroupView feeds DiffView through
// `<Lazy props={{ worktreeId, focused }}>`, an object literal rebuilt on every change. The view reloaded each time with
// byte-identical arguments (measured on a live switch: 4 `git_diff` for 2 involved spaces, one space 3 times), and every
// reload is a `git diff`, a reset of all highlighted rows and a rewrite of the table (133k node mutations for a 400-line
// file per space). A reload is for a different worktree, mode or base, never for focus.

// The stores a lazily loaded view pulls in call Tauri at import time; there is no Tauri in a test.
// Set before the dynamic imports below (a static import would run first).
window.__TAURI_INTERNALS__ = { invoke: async () => null, transformCallback: () => 0 };
// `agents.svelte.ts` (imported by the view) loads the real `@tauri-apps/api/window`, whose `dpi.js` links
// `SERIALIZE_TO_IPC_FN` from `api/core`: any other test's `core` mock (`{ invoke }` only, module mocks are process-wide)
// makes that link fail, in either file order. This view never touches the window, so the window module is replaced.
tauriMock("@tauri-apps/api/window", () => ({
	getCurrentWindow: () => ({ onFocusChanged: async () => () => {} }),
}));

let diffCalls: string[][];
let logCalls: string[];
let runCalls: string[][];
/** When set, `git_diff` rejects with it: hostd's `git <args>: <stderr>`. */
let diffError: string | null;
let diffFiles: unknown[] = [];
/** While set, `git apply` does not finish. */
let heldApply: Promise<void> | null = null;
// A complete stand-in instead of the real module: workspace.test.ts replaces `#lib/api.ts` with `{ errText }` for the whole
// process, so whether `import("#lib/api.ts")` yields the real one depends on file order. These are the three names the
// view and the stores it pulls in import; `api` is only called from `init()`s this test never runs.
await mockModule("#lib/api.ts", () => ({
	api: {},
	errText: String,
	git: {
		diff: async (id: string, mode: string, base?: string) => {
			diffCalls.push([id, mode, base ?? ""]);
			if (diffError) throw diffError;
			return { base: "main", files: diffFiles };
		},
		run: async (id: string, args: string[]) => {
			runCalls.push(args);
			if (args[0] === "log") logCalls.push(id);
			if (args[0] === "apply") await heldApply;
			return { code: 0, stdout: "", stderr: "" };
		},
	},
}));
// Every prefs mock is complete (`test/prefsMock.ts`): module mocks are process-wide, so a partial one breaks the
// `savePref` -> `setPref` link of whichever file runs after it.
await mockModule("#lib/stores/prefs.svelte.ts", () => prefsMock({ diff: { view: "unified" } }), {
	real: false,
});
await mockModule("#lib/settings/savePref.ts", () => ({ savePref: () => {} }));
await mockModule("#lib/components/diff/highlight.ts", () => ({ highlightFiles: async () => {} }));
/** The hunks the unified table was given. */
const seenHunks: { lines: unknown[] }[] = [];
await mockModule("#lib/components/diff/DiffTable.svelte", async () => ({
	default: (_anchor: unknown, props: { hunk: { lines: unknown[] } }) => void seenHunks.push(props.hunk),
}));

// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
await (await import("../../../test/uiKit.ts")).useRealKit("Button", "EmptyState", "Spinner");
const { toast } = await import("@codeatlasdev/ui");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Harness } = await import("../../../test/DiffViewHarness.svelte");
// `Lazy` renders nothing until its `import()` resolves, and that needs the event loop, not just microtasks. Loading the
// module here first means the harness's own import resolves from the cache within microtasks.
await import("#lib/components/DiffView.svelte");

let done: (() => void) | undefined;
beforeEach(
	() => (
		(diffCalls = []),
		(logCalls = []),
		(runCalls = []),
		(diffError = null),
		(diffFiles = []),
		(heldApply = null)
	),
);
afterEach(() => {
	done?.();
	done = undefined;
});

/** Let effects run and promise chains resolve: turns of the microtask queue, no wall clock. */
async function settle() {
	for (let i = 0; i < 10; i++) {
		flushSync();
		await tick();
		await Promise.resolve();
	}
}

/** `Lazy` imports the view with a real `import()`: wait for what it renders, not for a guessed number of turns. */
async function mounted(target: Element) {
	for (let i = 0; i < 2000 && !target.querySelector(".diff"); i++) await settle();
	expect(target.querySelector(".diff")).not.toBeNull();
}

async function setup(worktreeId: string) {
	const target = document.createElement("div");
	document.body.append(target);
	let set;
	const app = flushSync(() => mount(Harness, { target, props: { worktreeId, expose: (s) => (set = s) } }));
	done = () => (unmount(app), target.remove());
	await mounted(target);
	await settle();
	return set;
}

test("loads once on mount", async () => {
	await setup("w1");
	expect(diffCalls).toEqual([["w1", "base", ""]]);
});

test("flipping `focused` through a rebuilt props object does not reload the diff", async () => {
	const set = await setup("w1");
	for (const f of [true, false, true, false]) {
		set.focused(f);
		await settle();
	}
	expect(diffCalls).toHaveLength(1);
});

test("flipping `focused` does not refetch the commit list either (the base picker's `git log`)", async () => {
	const set = await setup("w1");
	expect(logCalls).toEqual(["w1"]);
	for (const f of [true, false, true, false]) {
		set.focused(f);
		await settle();
	}
	expect(logCalls).toEqual(["w1"]);
});

// Regression (#505): in a folder that is not a git repository the view raised git's whole usage text as an error toast.
test("outside a git repository the view says so, offers Initialize repository and reloads after it", async () => {
	// What git really prints there, in the shape hostd reports it.
	const plain = mkdtempSync(join(tmpdir(), "atlas-diff-"));
	try {
		const args = ["diff", "--no-color", "-U3", "--no-ext-diff"];
		const p = Bun.spawnSync(["git", "-C", plain, ...args], {
			env: { PATH: process.env.PATH, HOME: plain, LC_ALL: "C" },
		});
		diffError = `git ${args.join(" ")}: ${new TextDecoder().decode(p.stderr).trim()}`;
	} finally {
		rmSync(plain, { recursive: true, force: true });
	}
	expect(diffError).toContain("usage: git diff --no-index");
	const toasts: string[] = [];
	toast.error = (m: string) => toasts.push(m);

	await setup("w1");
	const body = () => document.body.textContent!.replace(/\s+/g, " ");
	expect(body()).toContain("This folder is not a git repository");
	expect(body()).not.toContain("--no-index");
	expect(document.body.querySelector(".toolbar")).toBeNull(); // no modes, no stage buttons
	expect(toasts).toEqual([]);

	diffError = null;
	[...document.body.querySelectorAll("button")]
		.find((b) => b.textContent!.trim() === "Initialize repository")!
		.click();
	await settle();
	expect(runCalls.filter((a) => a[0] === "init")).toEqual([["init"]]);
	expect(diffCalls).toHaveLength(2); // reloaded: the folder is a repository now
	expect(body()).not.toContain("not a git repository");
});

const oneFile = () => [
	{
		path: "a.ts",
		status: "modified",
		staged: false,
		binary: false,
		hunks: [
			{
				header: "@@ -1 +1 @@",
				old_start: 1,
				old_lines: 1,
				new_start: 1,
				new_lines: 1,
				lines: [
					{ kind: "del", text: "one", old_line: 1 },
					{ kind: "add", text: "two", new_line: 1 },
				],
			},
		],
	},
];
const page = () => document.body.textContent!.replace(/\s+/g, " ");

test("a diff that cannot be loaded says why, not 'No changes'", async () => {
	diffError = "git diff: fatal: unable to read index";
	await setup("w1");
	expect(page()).toContain("unable to read index");
	expect(page()).not.toContain("No changes");
});

test("a failed refresh keeps the diff; a failed switch of Compare does not show the old one under the new mode", async () => {
	diffFiles = oneFile();
	const set = await setup("w1");
	diffError = "git diff: fatal: unable to read index";
	(document.querySelector('button[title="Refresh"]') as HTMLButtonElement).click();
	await settle();
	expect(page()).toContain("unable to read index");
	expect(page()).toContain("a.ts");
	set.mode("working");
	await settle();
	expect(page()).toContain("unable to read index");
	expect(page()).not.toContain("a.ts");
});

test("two clicks on a hunk's + apply the patch once", async () => {
	const restore = stubLayout(600, 22);
	try {
		diffFiles = oneFile();
		await setup("w1");
		const held = Promise.withResolvers<void>();
		heldApply = held.promise;
		const plus = () => document.querySelector('button[title="Stage hunk"]') as HTMLButtonElement;
		plus().click();
		flushSync();
		expect(plus().disabled).toBe(true);
		plus().click();
		held.resolve();
		await settle();
		expect(runCalls.filter((a) => a[0] === "apply")).toHaveLength(1);
		expect(plus().disabled).toBe(false);
	} finally {
		restore();
	}
});

// Opening the diff of a 200,000-line file blocked the page for 0.5 to 0.9 s: deep `$state` copied every one of its
// 400,000 line objects into a proxy, twice (live audit, 1.5.0-alpha.32).
test("the lines of a large diff reach the table as git sent them, not copied one by one", async () => {
	const lines = Array.from({ length: 200 }, (_, i) => ({ kind: "add", new_no: i + 1, text: `line ${i}` }));
	diffFiles = [
		{
			path: "big.txt",
			status: "modified",
			staged: false,
			binary: false,
			hunks: [{ header: "@@ -0,0 +1,200 @@", old_start: 0, new_start: 1, lines }],
		},
	];
	seenHunks.length = 0;
	await setup("w-big");
	expect(seenHunks.length).toBeGreaterThan(0);
	expect(seenHunks[0].lines[0]).toBe(lines[0]);
});
