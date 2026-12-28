// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** The end of a turn: the result card, the wall, the stopped queue and the band of a session back from a terminal. */
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import * as fx from "./fixtures.ts";
import { checkOf } from "./checks.ts";
import { createRows } from "./rows.ts";
import { banded } from "./terminalBand.ts";
import { turnDiff } from "./turnDiff.ts";
import { viewTurn } from "./view.ts";

const { flushSync, mount, tick, unmount } = await import("svelte");
const { default: FileChange } = await import("./FileChange.svelte");
const { default: QueueCards } = await import("./QueueCards.svelte");
const { default: Thread } = await import("./Thread.svelte");
const { default: WallActions } = await import("./WallActions.svelte");

let done;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});
function show(component, props) {
	const view = mount(component, { target: document.body, props });
	done = () => unmount(view);
	flushSync();
}
const text = () => document.body.textContent.replace(/\s+/g, " ");
const button = (name) =>
	[...document.querySelectorAll("button")].find((b) => b.textContent.replace(/\s+/g, " ").includes(name));
const card = (events) => {
	const [data] = fx.turns({ input: { id: "t" }, events });
	return viewTurn(data.turn, data.input).blocks.find((b) => b.kind === "files");
};

test("only real tests, lints, typechecks and builds are checks", () => {
	for (const [command, ran] of [
		["bun test src/cart", "bun test src/cart"],
		["cd apps/desktop && TZ=UTC bun run test:unit", "bun run test:unit"],
		["npm test", "npm test"],
		["pnpm -r lint", "pnpm -r lint"],
		["yarn build", "yarn build"],
		["npx tsc --noEmit", "npx tsc --noEmit"],
		["cargo clippy --all-targets -- -D warnings", "cargo clippy --all-targets -- -D warnings"],
		["go vet ./...", "go vet ./..."],
		["bash -lc 'cargo test'", "cargo test"],
		["bun run lint && bun test", "bun run lint && bun test"],
	])
		expect([command, checkOf(command)]).toEqual([command, { command: ran, exact: true }]);
	for (const command of [
		'echo "bun test"',
		'grep -r "cargo test" docs',
		"git commit -m 'run the tests && build'",
		"bun add test",
		"npm install",
		"cat test.sh",
		"cargo test --help",
		"jest --version",
		"ls build",
		"cat <<EOF\nbun test\nEOF",
		"true || bun test",
	])
		expect([command, checkOf(command)]).toEqual([command, undefined]);
});

test("an exit status that is not the check's gives no verdict", () => {
	for (const command of [
		"bun test | tail -20",
		"bun test; echo done",
		"bun test && git push",
		"bun test || true",
	])
		expect([command, checkOf(command)?.exact]).toEqual([command, false]);
	expect(checkOf("bun test 2>&1 > /tmp/log")).toEqual({ command: "bun test", exact: true });
});

test("pass and fail come from the call's result, and the last run of a check is its result", () => {
	const block = card([
		fx.running,
		...fx.edit("e", "src/a.ts", 1, 0),
		...fx.call("1", "Bash", "bun test", false),
		...fx.call("2", "Bash", "bun test", true),
		...fx.call("3", "Bash", "cargo build", false),
		...fx.call("4", "Bash", "bun run lint | tail -1", true),
		fx.done,
	]);
	expect(block.checks).toEqual([
		{ command: "bun test", result: "passed" },
		{ command: "cargo build", result: "failed" },
		{ command: "bun run lint", result: "unknown" },
	]);
});

test("a change with no check says that none ran", () => {
	show(Thread, {
		turns: fx.turns({ input: { id: "t" }, events: [fx.running, ...fx.edit("e", "src/a.ts", 1, 0), fx.done] }),
	});
	expect(document.querySelector(".result").textContent).toContain("No checks ran");
});

test("a turn that changed nothing has no card", () => {
	expect(card([fx.running, ...fx.call("1", "Bash", "bun test"), fx.done])).toBeUndefined();
});

const call = (input, path = "src/a.ts") => ({ status: "ok", files: [{ path, op: "edited" }], input });

test("the turn's change is read from its calls only when they hold all of it", () => {
	const edit = call({ file_path: "/w/src/a.ts", old_string: "one", new_string: "two" });
	expect(turnDiff([edit], "src/a.ts", false)).toEqual(["- one", "+ two"]);
	const codex = call({ changes: [{ path: "/w/src/a.ts", diff: "@@ -1 +1 @@\n--- x\n+y\n" }] });
	expect(turnDiff([codex], "src/a.ts", false)).toEqual(["@@ -1 +1 @@", "- -- x", "+ y"]);
	const write = call({ file_path: "src/a.ts", content: "all\n" });
	expect(turnDiff([write], "src/a.ts", true)).toEqual(["+ all"]);
	expect(turnDiff([write], "src/a.ts", false)).toBeNull();
	expect(turnDiff([edit, call({ truncated: true })], "src/a.ts", false)).toBeNull();
	expect(turnDiff([edit, call(undefined)], "src/a.ts", false)).toBeNull();
});

const file = { path: "src/a.ts", op: "edited" };
const place = (diff) => ({ diff, openFile: () => {} });

test("an unfolded file says which change it shows", async () => {
	const asked = [];
	const diff = (path) => (
		asked.push(path),
		Promise.resolve([
			{ path, binary: false, hunks: [{ header: "@@", lines: [{ kind: "add", text: "now" }] }] },
		])
	);
	show(FileChange, {
		file,
		calls: [call({ file_path: "src/a.ts", old_string: "one", new_string: "two" })],
		place: place(diff),
	});
	expect(text()).toContain("This turn's change");
	expect(text()).toContain("+ two");
	expect(asked).toEqual([]);
	done();
	document.body.innerHTML = "";
	show(FileChange, { file, calls: [], place: place(diff) });
	await tick();
	await Promise.resolve();
	flushSync();
	expect(text()).toContain("compared with git");
	expect(text()).toContain("+ now");
});

test("a file of the card unfolds in place, and the fold line no longer repeats the files", () => {
	show(Thread, {
		turns: fx.turns({ input: { id: "t" }, events: fx.DONE }),
	});
	expect(document.querySelector(".fold").textContent).not.toContain("file");
	expect(document.querySelector(".result").textContent).toContain("Passed");
	const row = document.querySelector(".result button[aria-expanded]");
	expect(row.getAttribute("aria-expanded")).toBe("false");
	row.click();
	flushSync();
	expect(row.getAttribute("aria-expanded")).toBe("true");
});

const engine = (id, state) => ({ id, name: id, state, models: [{ id: "m", name: "m" }] });

test("a wall offers only an engine that is ready, and the reset only when the engine said it", () => {
	const took = [];
	const engines = [engine("claude", "ready"), engine("omp", "signed_out"), engine("codex", "ready")];
	show(WallActions, {
		why: "429 usage limit reached",
		agent: "claude",
		engines,
		onswitch: (e) => took.push(e.id),
		onretry: () => took.push("retry"),
	});
	expect(text()).not.toContain("back at");
	expect(text()).not.toContain("omp");
	button("Continue with codex").click();
	button("Retry").click();
	expect(took).toEqual(["codex", "retry"]);
	expect(text()).toContain("gets what was said here");
	done();
	document.body.innerHTML = "";
	show(WallActions, {
		why: "usage limit",
		resetsAt: Date.UTC(2030, 0, 1, 16),
		agent: "claude",
		engines: [engine("claude", "ready")],
		onswitch: () => {},
	});
	expect(text()).toContain("back at");
	expect(text()).not.toContain("Continue with");
});

test("a failure that is no wall offers no other engine", () => {
	show(WallActions, {
		why: "the tool crashed",
		agent: "claude",
		engines: [engine("codex", "ready")],
		onswitch: () => {},
	});
	expect(document.querySelector("button")).toBeNull();
});

test("the reset time outlives the retries that gave up", () => {
	const [{ turn }] = fx.turns({
		input: { id: "t" },
		events: [
			fx.running,
			{ type: "retrying", why: "usage_limit", attempt: 1, max: 1, delay_ms: 1, resets_at: 100 },
			fx.failed,
		],
	});
	expect([turn.retry, turn.resetsAt]).toEqual([undefined, 100_000]);
});

test("after a stop the queue says what is held and offers to send it", () => {
	const queue = [{ id: "q", text: "Then the changelog." }];
	show(QueueCards, {
		queue,
		paused: true,
		stopped: true,
		onchange: () => {},
		onedit: () => {},
		onresume: () => {},
		onsendnow: () => {},
	});
	expect(text()).toContain("Stopped. 1 message held");
	expect(button("Send it")).toBeDefined();
	expect(button("Send now")).toBeUndefined();
});

test("turns said in a terminal after the chat's own are one band that unfolds", () => {
	const turns = fx.turns(
		{ input: { id: "a", sent: { text: "here" } }, events: [fx.running, fx.done] },
		{
			input: { id: "b", terminal: true, sent: { text: "there" } },
			events: [...fx.call("1", "Edit", "src/a.ts"), ...fx.call("2", "Edit", "src/b.ts"), fx.done],
		},
		{ input: { id: "c", terminal: true, sent: { text: "more" } }, events: [fx.done] },
	);
	const rows = createRows()(turns, {});
	const folded = banded(rows, turns, new Set());
	expect(folded.filter((r) => r.kind === "band").map((r) => r.band)).toEqual([{ turns: 2, files: 2 }]);
	expect(folded.some((r) => r.turn !== "a" && r.kind !== "band")).toBe(false);
	const opened = banded(rows, turns, new Set(["band:b"]));
	expect(opened.filter((r) => r.kind !== "band")).toEqual(rows);
	const only = turns.slice(1);
	const history = createRows()(only, {});
	expect(banded(history, only, new Set())).toBe(history);
});
