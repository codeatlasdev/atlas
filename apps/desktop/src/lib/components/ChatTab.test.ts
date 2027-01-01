// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The project chat tab over hostd's wire: helpers, the engine's name, the model that runs.
import menus from "#lib/__fixtures__/chat-commands.json";
import { afterEach, expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";
import { tauriMock } from "../../../test/tauri.ts";
import { until } from "../../../test/until.ts";

const calls = [];
/** What is on disk, and the files the clipboard and the open panel name. */
let disk = {};
let copied = [];
/** hostd cannot read the conversation. */
let broken = false;
let log = [];
let options = {};
/** What hostd says of its own parts. */
let partsOff = [];
let capabilities = {};
/** What else hostd says of the conversation. */
let view = {};
let release;
/** What hostd answers words for a helper with. */
let told = () => ({ state: "read" });
/** A folder with nothing to say, as git answers it. */
const CLEAN = { branch: "main", upstream: null, ab: null, entries: [] };
let status = CLEAN;
const line = (seq, turn, event, extra = {}) => ({
	ev: "chat_run",
	conversation: extra.conversation,
	turn,
	seq,
	gen: 1,
	ts: Date.now() + seq,
	event,
	...extra,
});
tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name, raw = {}) => {
		if (name === "git_status") return status;
		if (name === "agent_mail" || name === "agent_names") return [];
		if (name === "clipboard_files" || name === "pick_files") return copied;
		if (name !== "host_call") return {};
		const { cmd, args } = raw;
		calls.push([cmd, args]);
		if (cmd === "info") return { parts_off: partsOff };
		if (cmd === "chat_open" && broken) throw { code: "chat.store", message: "disk: raw words of the host" };
		if (cmd === "chat_open" && partsOff.length)
			throw {
				code: "hostd.part_off",
				args: { part: "chat" },
				message: "chat is off",
			};
		if (cmd === "chat_profile") return { profile: { name: args.name, instructions: args.instructions } };
		if (cmd === "chat_open")
			return {
				...view,
				agent: "claude",
				cwd: "/w",
				capabilities,
				options,
				queue: { items: [], paused: false },
				asks: [],
			};
		if (cmd === "chat_release") return (release = Promise.withResolvers()).promise;
		if (cmd === "fs_stat") {
			if (!(args.path in disk)) throw { code: "fs.not_found", message: "no" };
			return { kind: "file", size: disk[args.path].length, mtime: 1 };
		}
		if (cmd === "fs_read") {
			const from = args.offset ?? 0;
			return {
				data: btoa(disk[args.path].slice(from, from + args.max)),
				truncated: false,
			};
		}
		if (cmd === "chat_tell") return told();
		if (cmd === "chat_send") return { state: "accepted", queued: false };
		if (cmd === "chat_picture_put") return args.last ? { hash: "h1" } : {};
		if (cmd === "chat_since") return { gen: 1, events: log };
		if (cmd === "chat_commands") return menus.claude;
		if (cmd === "chat_aside")
			return {
				aside: {
					...args,
					topic: args.id,
					answer: "",
					state: "running",
					asked_ms: 1,
				},
			};
		if (cmd === "chat_models")
			return {
				engines: {
					claude: {
						status: "ok",
						models: [{ id: "opus", label: "Opus Nine" }],
					},
				},
			};
		return {};
	},
}));

// Imported after the mock: a static import would bind the real Tauri API first.
const { m } = await import("#lib/i18n/m.ts");
const ChatTab = (await import("./ChatTab.svelte")).default;
const { ask } = await import("#lib/stores/ask.svelte.ts");
const { hostHealth } = await import("#lib/hostHealth.svelte.ts");
const { liveChat } = await import("#lib/projectChat/chats.svelte.ts");

let mounted;
let target;
const boxOf = () => {
	const box = target.querySelector(".composer textarea");
	return {
		box,
		write(text) {
			box.focus();
			box.value = text;
			box.setSelectionRange(text.length, text.length);
			box.dispatchEvent(new Event("input", { bubbles: true }));
			flushSync();
		},
		press(key) {
			box.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
			flushSync();
		},
	};
};
/** A conversation outlives its tab, and asks hostd again while its turn runs: in one process, during the next file. */
function endTurn(conversation) {
	const c = liveChat(conversation).conversation;
	for (let i = 0; i < 9 && c.running !== undefined; i++)
		c.push(line(c.cursor.seq + 1, c.running, { type: "phase", phase: "done" }, { conversation }));
	expect(c.running).toBeUndefined();
}
afterEach(() => {
	if (mounted) unmount(mounted);
	mounted = undefined;
	endTurn(`tab${n}`);
	target.remove();
	calls.length = 0;
	localStorage.clear();
	capabilities = {};
	view = {};
	options = {};
	partsOff = [];
	disk = {};
	copied = [];
	told = () => ({ state: "read" });
});

let n = 0;
async function open(events, shown = "go", focused = false) {
	const conversation = `tab${++n}`;
	log = events.map((e) => ({ ...e, conversation }));
	target = document.createElement("div");
	document.body.append(target);
	const tab = {
		id: conversation,
		kind: "chat",
		agent: "claude",
		conversation,
		worktreeId: "w",
	};
	mounted = mount(ChatTab, { target, props: { tab, focused } });
	await until(() => target.textContent.includes(shown), "the turn");
}
const button = (text) =>
	[...target.querySelectorAll("button")].find((b) => b.textContent.trim().includes(text));

/** One line of the header's "…" menu. */
function choose(text) {
	target.querySelector("header .more").click();
	flushSync();
	[...document.querySelectorAll("[role=menuitem]")].find((b) => b.textContent.includes(text)).click();
	flushSync();
}

const helperTurn = [
	line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
	line(2, "t", {
		type: "tool_started",
		call_id: "k",
		tool: "Task",
		summary: "look around",
	}),
	line(3, "t", {
		type: "child",
		id: "k",
		kind: "subagent",
		name: "Explore",
		state: "running",
	}),
	line(4, "t", {
		type: "tool_started",
		call_id: "r",
		tool: "Read",
		summary: "inside.ts",
		parent: "k",
	}),
	line(5, "t", {
		type: "tool_ended",
		call_id: "r",
		tool: "Read",
		ok: true,
		parent: "k",
	}),
];

test("a helper opens to its own calls, and Escape returns to the conversation", async () => {
	await open(helperTurn);
	expect(target.textContent).not.toContain("inside.ts");
	target.querySelector("button.child").click();
	flushSync();
	const pane = target.querySelector('[role="dialog"]');
	expect(pane.textContent).toContain("inside.ts");
	pane.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
	flushSync();
	expect(target.querySelector('[role="dialog"]')).toBeNull();
});

test("stopping one helper says it ends the turn, and stops only after the yes", async () => {
	await open(helperTurn);
	button("running").click();
	flushSync();
	const stop = [...target.querySelectorAll(".strips li button")].at(-1);
	stop.click();
	await until(() => ask.current, "the question");
	expect(calls.filter((c) => c[0] === "chat_stop")).toHaveLength(0);
	ask.current.resolve(true);
	ask.current = null;
	await until(() => calls.some((c) => c[0] === "chat_stop"), "the stop");
});

test("no model is claimed until the engine says which runs", async () => {
	await open(helperTurn);
	await until(() => calls.some((c) => c[0] === "chat_models"), "the model list");
	await Promise.resolve();
	flushSync();
	expect(target.querySelector("button.chat-pill").textContent).not.toContain("Opus Nine");
});

test("the live row names the engine", async () => {
	await open([line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } })]);
	expect(target.querySelector(".thread, .chat").textContent).toContain("Starting Claude Code");
});

test("F6: Cancel of After this turn tells hostd, and the release it stops is not a fault", async () => {
	capabilities = { terminal: true };
	await open(helperTurn);
	choose("Open in terminal");
	button("After this turn").click();
	await until(() => calls.some((c) => c[0] === "chat_release"), "the release");
	calls.length = 0;
	button("Cancel").click();
	await until(() => calls.some((c) => c[0] === "chat_open"), "hostd told");
	expect(calls.find((c) => c[0] === "chat_open")[1]).toMatchObject({ peek: false });
	release.reject({ code: "chat.release_cancelled", message: "cancelled" });
	await Promise.resolve();
	flushSync();
	expect(document.body.textContent).not.toContain("cancelled");
});

const signIns = () =>
	[...target.querySelectorAll("button")].filter((b) => b.textContent.trim() === "Sign in");
const box = () => target.querySelector("textarea");
const send = () => target.querySelector('button[aria-label="Send"]');

test("signed out under a failed turn is said by its card alone; the box keeps a draft and does not send it", async () => {
	options = { signed_in: false };
	await open([
		line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
		line(2, "t", {
			type: "notice",
			code: "turn_failed",
			params: { why: "401 unauthorized" },
		}),
		line(3, "t", { type: "phase", phase: "failed" }),
	]);
	await until(() => signIns().length, "the way to sign in");
	expect(signIns()).toHaveLength(1);
	expect(signIns()[0].closest(".error")).not.toBeNull();
	expect(target.textContent.split("is not signed in")).toHaveLength(2);
	expect(target.querySelector(".blocked").textContent.trim()).toBe("Sign in to send");
	box().value = "a draft";
	box().dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	expect([box().readOnly, box().disabled]).toEqual([false, false]);
	send().click();
	flushSync();
	expect(calls.filter((c) => c[0] === "chat_send")).toHaveLength(0);
	expect(box().value).toBe("a draft");
});

test("signed out before the first message is said by the box, which signs in", async () => {
	options = { signed_in: false };
	await open([], "is not signed in");
	expect(target.querySelector(".error")).toBeNull();
	expect(signIns()).toHaveLength(1);
	expect(signIns()[0].closest(".blocked")).not.toBeNull();
});

test("an empty chat says the mode and what is true of the folder; pressing a row writes and never sends", async () => {
	status = {
		branch: "feat/x",
		upstream: "origin/feat/x",
		ab: "+2 -0",
		entries: [],
	};
	options = { modes: ["manual", "plan"], mode: "manual" };
	target = document.createElement("div");
	document.body.append(target);
	const tab = { id: "empty", kind: "chat", agent: "claude", conversation: "empty", worktreeId: "w" };
	log = [];
	mounted = mount(ChatTab, { target, props: { tab } });
	await until(() => target.textContent.includes("2 commits not pushed"), "the fact");
	expect(target.textContent).toContain("It asks before it edits a file");
	button("Ask it to push").click();
	await until(() => target.querySelector("textarea").value.includes("feat/x"), "the words in the box");
	expect(calls.map((c) => c[0])).not.toContain("chat_send");
	status = CLEAN;
	options = {};
});

// Seen in the real app after three crashes in a minute: "Chat is off" stood there twice, one line under the other.
test("a chat that is off in the terminal host says so once", async () => {
	partsOff = [{ part: "chat", code: "crash_loop" }];
	target = document.createElement("div");
	document.body.append(target);
	const tab = { id: "off", kind: "chat", agent: "claude", conversation: "off", worktreeId: "w" };
	mounted = mount(ChatTab, { target, props: { tab } });
	await until(
		() => calls.some(([c]) => c === "chat_open") && /comes back by itself/.test(target.textContent),
		"the notice",
	);
	await new Promise((r) => setTimeout(r, 0));
	flushSync();
	expect(target.textContent.match(/Chat is off/g)).toHaveLength(1);
	// It is back: the conversation is read again, and nothing goes on saying it is off.
	partsOff = [];
	await hostHealth.refresh();
	await until(() => !/Chat is off/.test(target.textContent), "the notice gone");
	await until(() => calls.some(([c]) => c === "chat_since"), "the record read again");
});

test("the box knows the engine's commands, and Atlas's own word is done here and never sent", async () => {
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	const before = ws.doc.worktrees;
	ws.doc.worktrees = [
		{
			id: "w",
			repoId: "w",
			name: "shop",
			path: "/w",
			branch: "main",
			lastActivityAt: 0,
		},
	];
	await open([
		line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
		line(2, "t", { type: "phase", phase: "done" }),
	]);
	const { box, write, press } = boxOf();
	const names = () => [...target.querySelectorAll("[role=option] .name")].map((e) => e.textContent);
	write("/real");
	await until(() => names().length, "the engine's list");
	expect(names()).toEqual(["/real-tests"]);
	write("/clear");
	expect(names()).toEqual(["/new"]);
	calls.length = 0;
	press("Enter");
	await until(() => calls.some((c) => c[0] === "chat_open"), "the new chat");
	expect(calls.find((c) => c[0] === "chat_open")[1]).toEqual({
		agent: "claude",
		cwd: "/w",
	});
	expect([calls.some((c) => c[0] === "chat_send"), box.value]).toEqual([false, ""]);
	ws.doc.worktrees = before;
});

test("/btw asks beside the turn: nothing is sent, and Escape closes the answer before it stops anything", async () => {
	capabilities = { aside: true, steer: true };
	await open([line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } })]);
	const { box, write, press } = boxOf();
	write("/btw why a float?");
	expect(target.querySelector(".under").textContent).toContain("Enter asks on the side");
	press("Enter");
	await until(() => calls.some((c) => c[0] === "chat_aside"), "the question");
	expect(calls.find((c) => c[0] === "chat_aside")[1].question).toBe("why a float?");
	expect(calls.some((c) => c[0] === "chat_send" || c[0] === "chat_steer")).toBe(false);
	expect(box.value).toBe("");
	const sheet = () => target.querySelector("section.sheet");
	expect(sheet().textContent).toContain("why a float?");
	press("Escape");
	expect([sheet(), calls.some((c) => c[0] === "chat_stop")]).toEqual([null, false]);
	press("Escape");
	await until(() => calls.some((c) => c[0] === "chat_stop"), "the stop");
});

test("where the engine cannot answer on the side, /btw says so and keeps the words", async () => {
	capabilities = { aside: false };
	await open(helperTurn);
	const { box, write, press } = boxOf();
	write("/btw");
	expect(target.querySelector("[role=option]").textContent).toContain("cannot answer on the side");
	write("/btw why?");
	press("Enter");
	expect([box.value, calls.some((c) => c[0] === "chat_send" || c[0] === "chat_aside")]).toEqual([
		"/btw why?",
		false,
	]);
});

const SHOT = "/Users/ana/Downloads/CleanShot 2026-12-31 at 18.38.30@2x.png";
const PNG = "\x89PNG\r\n\x1a\nrest";
const sentTexts = () => calls.filter(([cmd]) => cmd === "chat_send").map(([, a]) => [a.text, a.images]);
const done = [
	line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
	line(2, "t", { type: "phase", phase: "done" }),
];
function paste(box, text, files = []) {
	const e = new Event("paste", { bubbles: true, cancelable: true });
	e.clipboardData = {
		files,
		getData: (type) => (type === "text/plain" ? text : ""),
	};
	box.dispatchEvent(e);
	return e;
}

// Reported 2026-12-31: a picture copied in Finder came with its path written in the box.
test("a picture copied in the file manager is a picture, with no path in the words", async () => {
	disk = { [SHOT]: PNG };
	copied = [SHOT];
	await open(done);
	const { box, press } = boxOf();
	const e = paste(box, SHOT.split("/").at(-1), [
		new File([PNG], SHOT.split("/").at(-1), { type: "image/png" }),
	]);
	expect(e.defaultPrevented).toBe(true);
	await until(() => target.querySelector(".thumb img"), "the picture");
	expect(box.value).toBe("");
	press("Enter");
	await until(() => sentTexts().length, "the message");
	expect(sentTexts()).toEqual([["", [{ mime: "image/png", hash: "h1" }]]]);
	expect(target.textContent).not.toContain("/Users/ana");
});

test("any other file is linked from its folder: a chip here, its whole path for the engine", async () => {
	disk = { "/Users/ana/Doc umentos/plano.pdf": "%PDF" };
	copied = ["/Users/ana/Doc umentos/plano.pdf"];
	await open(done);
	const { box, write, press } = boxOf();
	target.querySelector('[aria-label="Attach files"]').click();
	await until(() => target.querySelector(".composer .file"), "the chip");
	expect(target.querySelector(".composer .file").textContent.trim()).toBe("plano.pdf");
	write("read this");
	press("Enter");
	await until(() => sentTexts().length, "the message");
	expect(sentTexts()[0][0]).toBe('read this\n\n@"/Users/ana/Doc umentos/plano.pdf"');
	await until(() => target.querySelector(".sent .file"), "the chip of what was sent");
	expect([...target.querySelectorAll(".sent .bubble")].at(-1).textContent).toBe("read this");
	expect(box.value).toBe("");
});

test("a pasted path that is there is a chip; one that is not stays as words; a table's own picture is not taken", async () => {
	disk = { "/tmp/a.log": "x" };
	await open(done);
	const { box } = boxOf();
	paste(box, "/tmp/a.log");
	await until(() => target.querySelector(".composer .file"), "the chip");
	expect(box.value).toBe("");
	paste(box, "/tmp/gone.log");
	await until(() => box.value === "/tmp/gone.log", "the words");
	const table = paste(box, "1\t2", [new File([PNG], "image.png", { type: "image/png" })]);
	expect(table.defaultPrevented).toBe(false);
	expect(target.querySelector(".thumb")).toBeNull();
});

/** The helper's page of `helperTurn`, and its box. */
function helperPage() {
	target.querySelector("button.child").click();
	flushSync();
	const pane = target.querySelector('[role="dialog"]');
	const box = pane.querySelector(".composer textarea");
	return {
		pane,
		box,
		write(text) {
			box.focus();
			box.value = text;
			box.setSelectionRange(text.length, text.length);
			box.dispatchEvent(new Event("input", { bubbles: true }));
			flushSync();
		},
		press(key) {
			box.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
			flushSync();
		},
	};
}
const messages = () => calls.filter((c) => ["chat_tell", "chat_send", "chat_steer"].includes(c[0]));

test("words on a running helper's page go to that helper and stand in its thread, not in the conversation", async () => {
	capabilities = { helpers: "direct", steer: true };
	await open(helperTurn);
	const { pane, box, write, press } = helperPage();
	write("use the old parser");
	press("Enter");
	await until(() => messages().length, "the command");
	const [[cmd, args]] = messages();
	expect([cmd, args.helper, args.text]).toEqual(["chat_tell", "k", "use the old parser"]);
	const conversation = `tab${n}`;
	liveChat(conversation).conversation.push(
		line(
			6,
			"t",
			{ type: "notice", code: "told", params: { helper: "k" } },
			{
				conversation,
				prompt: {
					client_id: args.client_id,
					text: args.text,
					steer: true,
					parent: "k",
				},
			},
		),
	);
	flushSync();
	await until(() => pane.querySelector(".sent .bubble")?.textContent === "use the old parser", "the words");
	expect(pane.querySelector('.sent [data-receipt="joined"]')).not.toBeNull();
	expect(box.value).toBe("");
	press("Escape");
	expect([...target.querySelectorAll(".sent .bubble")].map((b) => b.textContent)).toEqual(["go"]);
});

test("words a helper's model has not had say they wait, then that it got them, in the same place", async () => {
	capabilities = { helpers: "direct", steer: true };
	told = () => ({ state: "accepted", held: true });
	await open(helperTurn);
	const { pane, write, press } = helperPage();
	write("use the old parser");
	press("Enter");
	await until(() => messages().length, "the command");
	const { client_id, text } = messages()[0][1];
	const conversation = `tab${n}`;
	const push = (seq, event, extra) =>
		liveChat(conversation).conversation.push(line(seq, "t", event, { conversation, ...extra }));
	push(
		6,
		{ type: "notice", code: "told", params: { helper: "k" } },
		{ prompt: { client_id, text, steer: true, parent: "k", held: true } },
	);
	await until(() => pane.querySelector('.sent [data-state="queued"]'), "it waits");
	expect(pane.querySelector(".sent [data-receipt]")).toBeNull();
	expect(pane.querySelector('[role="status"]')?.textContent ?? "").not.toContain("no confirmation");
	push(7, { type: "notice", code: "message", params: { id: client_id, state: "read" } });
	await until(() => pane.querySelector('.sent [data-receipt="joined"]'), "it was read");
	expect(pane.querySelectorAll(".sent [data-state]")).toHaveLength(0);
	expect([...pane.querySelectorAll(".sent .bubble")].filter((b) => b.textContent === text)).toHaveLength(1);
});

test("a helper that is over refuses: the words stay, and go through the main agent", async () => {
	capabilities = { helpers: "direct", steer: true };
	told = () => {
		throw { code: "chat.helper_gone", message: "not running" };
	};
	await open(helperTurn);
	const { pane, box, write, press } = helperPage();
	write("stop at the tests");
	press("Enter");
	await until(
		() => box.value === "stop at the tests" && box.placeholder.includes("pass this on"),
		"the relay",
	);
	calls.length = 0;
	press("Enter");
	await until(() => messages().length, "the message");
	const [[cmd, args]] = messages();
	expect(cmd).toBe("chat_steer");
	expect(args.text).toContain("Explore");
	expect(args.text).toContain("> stop at the tests");
	await until(
		() => pane.querySelector('[role="status"]')?.textContent.includes("Given to Claude Code"),
		"what became of it",
	);
});

test("where the engine has no way to its helpers, or hostd does not say, the box asks the main agent", async () => {
	await open(helperTurn);
	const { pane, box, write, press } = helperPage();
	expect(box.placeholder).toContain("Claude Code");
	expect(box.placeholder).toContain("pass this on");
	write("and the docs");
	press("Enter");
	await until(() => messages().length, "the message");
	expect(messages().map((c) => c[0])).toEqual(["chat_send"]);
	await until(
		() => pane.querySelector('[role="status"]')?.textContent.includes("Claude Code gets this"),
		"what became of it",
	);
});

test("what is typed to a helper is still there after going back and opening it again", async () => {
	await open(helperTurn);
	const first = helperPage();
	first.write("half a thought");
	first.press("Escape");
	expect(target.querySelector('[role="dialog"]')).toBeNull();
	expect(helperPage().box.value).toBe("half a thought");
	expect(boxOf().box.value).toBe("");
});

// Screen review 2026-12-31: the raw error, nothing to press, and a box that looked ready.
test("a conversation that could not be opened says so, takes no message, and opens on Try again", async () => {
	broken = true;
	await open(done, "Could not open");
	const { write, press } = boxOf();
	write("hello");
	press("Enter");
	expect(sentTexts()).toEqual([]);
	broken = false;
	[...target.querySelectorAll(".composer .blocked button")].at(-1).click();
	await until(() => !target.textContent.includes("Could not open"), "the conversation");
	press("Enter");
	await until(() => sentTexts().length, "the message");
});

// The box, 2026-12-31: what a person does without waiting for it.
test("Enter while a dropped picture is still being read sends both together, once", async () => {
	disk = { "/tmp/shot.png": PNG };
	await open(done);
	const { box, write, press } = boxOf();
	copied = ["/tmp/shot.png"];
	write("look at this");
	paste(box, "shot.png", [new File([PNG], "shot.png", { type: "image/png" })]);
	press("Enter");
	expect(sentTexts()).toEqual([]);
	await until(() => sentTexts().length, "the message");
	expect(sentTexts()).toEqual([["look at this", [{ mime: "image/png", hash: "h1" }]]]);
	expect([box.value, target.querySelector(".thumb")]).toEqual(["", null]);
});

test("the up arrow brings back what was said in this conversation, also after the tab was opened again", async () => {
	await open([
		...done,
		line(3, "u", { type: "phase", phase: "running" }, { prompt: { client_id: "u", text: "second" } }),
		line(4, "u", { type: "phase", phase: "done" }),
	]);
	const { box, press } = boxOf();
	press("ArrowUp");
	expect(box.value).toBe("second");
	press("ArrowUp");
	expect(box.value).toBe("go");
	press("ArrowDown");
	press("ArrowDown");
	expect(box.value).toBe("");
});

test("typing or pasting with the focus on the conversation writes in the box; a shortcut or a button does not", async () => {
	await open(done);
	const { box } = boxOf();
	const chat = target.querySelector("[data-chat]");
	const key = (on, init) =>
		on.dispatchEvent(new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init }));
	chat.focus();
	key(chat, { key: "c", metaKey: true });
	key(chat, { key: " " });
	expect(document.activeElement).toBe(chat);
	const press = target.querySelector(".composer button");
	press.focus();
	key(press, { key: "a" });
	expect(document.activeElement).toBe(press);
	chat.focus();
	key(chat, { key: "a" });
	expect(document.activeElement).toBe(box);
	chat.focus();
	paste(chat, "pasted words");
	await until(() => box.value === "pasted words", "the words");
});

test("Enter in an empty box sends what waits after a stop, and the line under it says so", async () => {
	const waits = { items: [{ client_id: "q", text: "then this" }], paused: true };
	await open([...done, line(3, "", { type: "notice", code: "queue", params: {} }, { queue: waits })]);
	const { press } = boxOf();
	expect(target.querySelector(".under").textContent).toContain(m.chat_queue_resume_hint());
	press("Enter");
	await until(() => calls.some((c) => c[0] === "chat_queue"), "the queue");
	expect(calls.find((c) => c[0] === "chat_queue")[1].op).toEqual({ do: "resume" });
	expect(sentTexts()).toEqual([]);
});

const delegated = [
	line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
	line(
		2,
		"t",
		{
			type: "child",
			id: "other",
			kind: "delegation",
			agent: "omp",
			name: "shop/omp",
			title: "check the docs",
			state: "running",
		},
		{ chat: "other" },
	),
];

test("a helper of another engine is in the list of helpers, opens its own chat, and stops alone", async () => {
	const { ws } = await import("#lib/stores/workspace.svelte.ts");
	const saved = { ...ws.doc };
	Object.assign(ws.doc, { tabs: [], groups: [], layouts: {}, focusedGroup: {} });
	ws.doc.worktrees = [{ id: "w", repoId: "w", name: "w", path: "/w", isMain: true }];
	ws.select("w");
	try {
		await open(delegated);
		button("Helpers").click();
		await until(() => (flushSync(), document.querySelector('li [data-state="running"]')), "the list");
		const row = document.querySelector('li [data-state="running"]');
		expect(row.textContent).toContain("shop/omp");
		expect(row.textContent).toContain("check the docs");
		row.click();
		await until(() => ws.doc.tabs.some((t) => t.conversation === "other"), "its own chat");
		// Not drawn over this one, as a helper inside the engine is.
		expect(target.querySelector('.helper[role="dialog"]')).toBeNull();
		calls.length = 0;
		target.querySelector(".strips .count").click();
		flushSync();
		[...target.querySelectorAll(".strips li button")].find((b) => b.textContent.includes("Stop")).click();
		await until(() => calls.some(([c]) => c === "chat_stop"), "the stop");
		expect(calls.find(([c]) => c === "chat_stop")[1].conversation).toBe("other");
		expect(ask.current).toBeNull();
	} finally {
		Object.assign(ws.doc, saved);
	}
});

test("the chat says the name it was given, and leads back to who started it", async () => {
	view = { profile: { name: "Marina" }, parent: "chat:boss" };
	await open(done);
	expect(target.querySelector("header .name").textContent).toContain("Marina");
	calls.length = 0;
	button("Back to who started it").click();
	await until(() => calls.some(([c]) => c === "chat_open"), "the other chat");
	expect(calls.find(([c]) => c === "chat_open")[1]).toMatchObject({ conversation: "boss", peek: true });
});

test("Customize keeps the name and the instructions, and nothing is sent to the engine", async () => {
	await open(done);
	calls.length = 0;
	choose("Customize");
	await until(() => (flushSync(), document.querySelector(".profile textarea")), "the dialog");
	for (const [field, text] of [
		["input", "Marina"],
		["textarea", "Be brief."],
	]) {
		const box = document.querySelector(`.profile ${field}`);
		box.value = text;
		box.dispatchEvent(new Event("input", { bubbles: true }));
	}
	flushSync();
	[...document.querySelectorAll("dialog button, [role=dialog] button")]
		.find((b) => b.textContent.trim() === "Save")
		.click();
	await until(() => calls.some(([c]) => c === "chat_profile"), "the profile");
	expect(calls.find(([c]) => c === "chat_profile")[1]).toMatchObject({
		name: "Marina",
		instructions: "Be brief.",
	});
	expect(calls.map(([c]) => c)).not.toContain("chat_send");
	await until(
		() => (flushSync(), target.querySelector("header .name").textContent.includes("Marina")),
		"its name",
	);
});

test("a chat that comes to the front takes the next key, and never from where the person types", async () => {
	const turn = [
		line(1, "t", { type: "phase", phase: "running" }, { prompt: { client_id: "t", text: "go" } }),
	];
	await open(turn, "go", true);
	const box = () => target.querySelector("textarea");
	await until(() => document.activeElement === box(), "the cursor in the box");
	unmount(mounted);
	const search = document.body.appendChild(document.createElement("input"));
	search.focus();
	await open(turn, "go", true);
	await until(box, "the box");
	await new Promise((r) => setTimeout(r, 30));
	expect(document.activeElement).toBe(search);
	search.remove();
});
