// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Work, live (alpha.33): what the agent looks at is large until it goes on, paths read from the conversation's
 * folder, the live row carries the turn's counts, an edit shows its lines, a failed helper says why, the plan is said
 * once, and a part of a picture can be marked.
 */
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";

/** Which watched elements are on screen, by the test's word. */
let onScreen = true;
const watched = new Set();
const realIO = globalThis.IntersectionObserver;
globalThis.IntersectionObserver = class {
	constructor(cb) {
		this.cb = cb;
	}
	observe(target) {
		const tell = () => this.cb([{ target, isIntersecting: onScreen }]);
		watched.add(tell);
		tell();
	}
	unobserve() {}
	disconnect() {}
};
afterAll(() => (globalThis.IntersectionObserver = realIO));

const { flushSync, mount, unmount } = await import("svelte");
const { applyLine, emptyThread } = await import("./model.ts");
const { viewTurn } = await import("./view.ts");
const { previewOf } = await import("./tools.ts");
const { cropOf, nudge, rectOf } = await import("./region.ts");
const { parseLine } = await import("./wire.ts");
const { default: Mark } = await import("./Mark.svelte");
const { default: Chat } = await import("./Chat.svelte");
const { default: ChildRow } = await import("./ChildRow.svelte");
const { STATES } = await import("./gallery/states.ts");

let done;
afterEach(() => {
	done?.();
	done = undefined;
	onScreen = true;
	watched.clear();
	localStorage.clear();
	document.body.innerHTML = "";
});
function show(component, props) {
	const view = mount(component, { target: document.body, props });
	done = () => unmount(view);
	flushSync();
}

const run = (events) => {
	let thread = emptyThread();
	events.forEach((event, i) => {
		thread = applyLine(thread, parseLine({ task_id: "t1", seq: i + 1, ts: 1000 + i, event })!).thread;
	});
	return thread.turns[0];
};
const running = { type: "phase", phase: "running" };
const start = (id, tool, summary) => ({ type: "tool_started", call_id: id, tool, summary });
const end = (id, tool, extra = {}) => ({ type: "tool_ended", call_id: id, tool, ok: true, ...extra });
const picture = (hash, call_id, target = "/w/shop/cart.png") => ({
	type: "picture",
	hash,
	mime: "image/png",
	width: 800,
	height: 600,
	bytes: 1,
	origin: "read",
	target,
	call_id,
});

test("a picture is large while it is looked at, with the one of the same target before it, and small once the agent goes on", () => {
	const events = [
		running,
		start("a", "Read", "cart.png"),
		picture("h1", "a"),
		end("a", "Read"),
		start("b", "Read", "cart.png"),
		picture("h2", "b"),
		end("b", "Read"),
	];
	const stage = viewTurn(run(events), { id: "t1" }).blocks.find((b) => b.kind === "stage");
	expect(stage?.pictures.map((p) => p.hash)).toEqual(["h2"]);
	expect(stage?.history.map((p) => p.hash)).toEqual(["h1", "h2"]);

	const on = viewTurn(run([...events, start("c", "Bash", "bun test")]), { id: "t1" }).blocks;
	expect(on.map((b) => b.kind)).toEqual(["group"]);
	expect(on[0].pictures.map((p) => p.hash)).toEqual(["h1", "h2"]);
});

// Incident (maintainer, 2027-01-01): Copy in the viewer did nothing. WebKit's clipboard takes PNG only
// (`ClipboardItem.supports("image/webp")` is false) and an agent's screenshot is WebP.
test("a picture that is not PNG is on the clipboard as PNG, asked for inside the press", async () => {
	const held = [
		globalThis.ClipboardItem,
		globalThis.createImageBitmap,
		globalThis.OffscreenCanvas,
		Object.getOwnPropertyDescriptor(navigator, "clipboard"),
	];
	const wrote = [];
	globalThis.ClipboardItem = class {
		constructor(data) {
			for (const type of Object.keys(data))
				if (type !== "image/png") throw new Error(`${type} is not supported`);
			this.data = data;
		}
	};
	globalThis.createImageBitmap = async () => ({ width: 2, height: 1, close() {} });
	globalThis.OffscreenCanvas = class {
		getContext = () => ({ drawImage() {} });
		convertToBlob = async ({ type }) => new Blob(["png"], { type });
	};
	Object.defineProperty(navigator, "clipboard", {
		configurable: true,
		value: { write: async (items) => void wrote.push(...items) },
	});
	try {
		const { copyPicture } = await import("../copyPicture.ts");
		const asked = copyPicture(Promise.resolve(new Blob(["webp"], { type: "image/webp" })));
		// Before anything is awaited: WebKit drops the permission of the press otherwise.
		expect(wrote).toHaveLength(1);
		await asked;
		expect((await wrote[0].data["image/png"]).type).toBe("image/png");
		// One that cannot be decoded is said, though the clipboard took the promise.
		globalThis.createImageBitmap = async () => Promise.reject(new Error("Cannot decode"));
		const broken = copyPicture(Promise.resolve(new Blob(["?"], { type: "image/webp" })));
		expect(await broken.catch((e) => e.message)).toBe("Cannot decode");
	} finally {
		[globalThis.ClipboardItem, globalThis.createImageBitmap, globalThis.OffscreenCanvas] = held;
		if (held[3]) Object.defineProperty(navigator, "clipboard", held[3]);
		else delete navigator.clipboard;
	}
});

// The newest picture used to stay large in the thread to the end of the turn, over everything done since.
test("every picture and changed file of the conversation is one press from the message box", async () => {
	const { changedFiles } = await import("./pictures.ts");
	const edit = (id, path, op) => [start(id, "Edit", path), end(id, "Edit", { files: [{ path, op }] })];
	const turns = [
		{
			input: { id: "t1" },
			turn: run([running, ...edit("a", "/w/shop/a.ts", "added"), ...edit("b", "/w/shop/b.ts", "edited")]),
		},
		{ input: { id: "t2" }, turn: run([running, ...edit("c", "/w/shop/a.ts", "edited")]) },
	];
	// Last touched first, read from the conversation's folder; one made here stays new.
	expect(changedFiles(turns, "/w/shop").map((f) => [f.path, f.op])).toEqual([
		["a.ts", "added"],
		["b.ts", "edited"],
	]);
});

test("the picture under the comparison stands in no strip until the turn settles", () => {
	const events = [
		running,
		start("a", "Read", "cart.png"),
		picture("h1", "a"),
		end("a", "Read"),
		start("b", "Read", "cart.png"),
		picture("h2", "b"),
	];
	const strips = (v) =>
		v.blocks.flatMap((b) => (b.kind === "stage" ? [] : (b.pictures ?? []).map((p) => p.hash)));
	expect(strips(viewTurn(run(events), { id: "t1" }))).toEqual([]);
	const settled = run([...events, end("b", "Read"), { type: "phase", phase: "done" }]);
	expect(strips(viewTurn(settled, { id: "t1" }))).toEqual(["h1", "h2"]);
});

test("paths are read from the conversation's folder, and the whole one is kept; commands are not rewritten", () => {
	const turn = run([
		running,
		start("a", "Edit", "/w/shop/src/cart.ts"),
		end("a", "Edit", { files: [{ path: "/w/shop/src/cart.ts", op: "edited", added: 4, removed: 1 }] }),
		start("b", "Read", "/w/shopping/x.ts"),
		start("c", "Bash", "/w/shop/run.sh"),
	]);
	const view = viewTurn(turn, { id: "t1" }, { folder: "/w/shop/" });
	const call = view.blocks.find((b) => b.kind === "call").call;
	expect([call.summary, call.full, call.files[0].path]).toEqual([
		"src/cart.ts",
		"/w/shop/src/cart.ts",
		"src/cart.ts",
	]);
	expect(view.live.calls.map((c) => c.summary)).toEqual(["/w/shop/run.sh", "/w/shopping/x.ts"]);
	// The live row's numbers are the turn's so far.
	expect(view.live.files).toEqual({ count: 1, added: 4, removed: 1 });
});

test("an edit shows at most eight changed lines, what went and what came, without the lines that stayed", () => {
	const old = ["keep", ...Array.from({ length: 9 }, (_, i) => `old${i}`), "tail"].join("\n");
	const next = ["keep", ...Array.from({ length: 9 }, (_, i) => `new${i}`), "tail"].join("\n");
	const lines = previewOf({ tool: "Edit", input: { old_string: old, new_string: next } });
	expect(lines).toEqual(["- old0", "- old1", "- old2", "- old3", "+ new0", "+ new1", "+ new2", "+ new3"]);
});

test("a region is cut at the picture's own resolution, inside its edges", () => {
	expect(cropOf({ x: 0.25, y: 0.5, w: 0.5, h: 0.25 }, 1280, 800)).toEqual({ x: 320, y: 400, w: 640, h: 200 });
	// Dragged up and to the left, past the corner.
	expect(rectOf({ x: 0.5, y: 0.5 }, { x: -1, y: 0.25 })).toEqual({ x: 0, y: 0.25, w: 0.5, h: 0.25 });
	expect(nudge({ x: 0.9, y: 0, w: 0.1, h: 0.1 }, "ArrowRight", false).x).toBeCloseTo(0.9);
	expect(nudge({ x: 0, y: 0, w: 0.02, h: 0.02 }, "ArrowLeft", true).w).toBeCloseTo(0.02);
});

test("a region is marked and described with the keyboard alone", () => {
	const marked = [];
	show(Mark, { url: "data:,x", name: "cart", onmark: (rect, words) => marked.push([rect, words]) });
	const region = document.querySelector('[role="application"]');
	const key = (k, shiftKey = false) =>
		region.dispatchEvent(new KeyboardEvent("keydown", { key: k, shiftKey, bubbles: true }));
	key("ArrowRight");
	key("ArrowDown", true);
	const words = document.querySelector("input");
	words.value = "too low";
	words.dispatchEvent(new Event("input", { bubbles: true }));
	document.querySelector("form").requestSubmit();
	flushSync();
	expect(marked).toHaveLength(1);
	expect(marked[0][1]).toBe("too low");
	expect(marked[0][0].x).toBeCloseTo(0.27);
	expect(marked[0][0].h).toBeCloseTo(0.52);
});

test("the plan is said above the box only while it is out of sight", () => {
	const strip = () => document.querySelector(".strips .plan");
	show(Chat, STATES.working());
	expect(document.body.textContent).toContain("Open the pull request");
	expect(strip()).toBeNull();
	onScreen = false;
	for (const tell of watched) tell();
	flushSync();
	expect(strip()?.textContent).toContain("Create the coupon");
});

test("a helper that failed says why, or that it did not say", () => {
	const why = (extra) => {
		const item = { kind: "child", childKind: "subagent", name: "tests", state: "failed", startedAt: 0 };
		show(ChildRow, { item: { ...item, ...extra } });
		const text = document.querySelector(".doing").textContent;
		done();
		done = undefined;
		return text;
	};
	expect(why({ result: "3 tests failed", title: "Run the tests" })).toBe("3 tests failed");
	expect(why({ title: "Run the tests" })).toBe("It did not say why.");
});

test("the second picture of a target comes with a handle to compare it with the first", () => {
	show(Chat, STATES.compare());
	const handle = document.querySelector('.stage input[type="range"]');
	expect(handle?.getAttribute("aria-label")).toBe("Before and after: drag to compare");
	handle.value = "80";
	handle.dispatchEvent(new Event("input", { bubbles: true }));
	flushSync();
	expect(document.querySelector(".stage .before").style.clipPath).toBe("inset(0 20% 0 0)");
});
