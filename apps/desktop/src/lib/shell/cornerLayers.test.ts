// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterAll, afterEach, expect, test } from "bun:test";

// #1525 and the owner's rule after it: a card belongs to the layer that was on top when it was born. A modal that opens
// later covers it (below the scrim, inert, its time paused); one born while the modal is open is above it and pressable.
// Real column, real cards, real kit dialogs.
await (await import("../../../test/uiKit.ts")).useRealKit("Dialog", "Button");
const { flushSync, mount, unmount } = await import("svelte");
const { default: Harness } = await import("../../../test/CornerDialogHarness.svelte");
const { corner } = await import("./corner.svelte.ts");

// Reduced motion: cards and dialogs come and go at once.
const realMatchMedia = window.matchMedia;
window.matchMedia = (q) => ({
	matches: q.includes("reduce"),
	addEventListener() {},
	removeEventListener() {},
	media: q,
});
afterAll(() => (window.matchMedia = realMatchMedia));

let done;
afterEach(async () => {
	done?.();
	await settle();
	corner.reset();
	document.body.innerHTML = "";
});
const settle = async () => {
	flushSync();
	await new Promise((r) => setTimeout(r, 30));
	flushSync();
};
function start() {
	const pressed: string[] = [];
	const running: Record<string, boolean> = {};
	const target = document.body.appendChild(document.createElement("div"));
	const h = flushSync(() =>
		mount(Harness, {
			target,
			props: { onpress: (id) => pressed.push(id), ontime: (id, on) => (running[id] = on) },
		}),
	);
	done = () => (unmount(h), (done = undefined));
	return { h, pressed, running };
}
const card = (id: string) => document.querySelector<HTMLElement>(`[data-corner-card="${id}"]`);
/** The layer a card is drawn in: "page", or the body text of the innermost dialog that holds it. */
function layer(id: string) {
	const el = card(id);
	if (!el) return "not drawn";
	const dialog = el.closest("dialog");
	if (!dialog) return el.closest("#atlas-corner") ? "page" : "loose";
	return dialog.querySelector("p").textContent;
}
const toast = (id: string, more = {}) => ({ id, kind: "toast" as const, ...more });
const tip = { id: "tip", kind: "suggestion" as const };

test("cards already on screen when a dialog opens stay in the page's column, their toasts' time stopped", async () => {
	const { h, running } = start();
	h.set([tip]);
	await settle();
	expect(layer("tip")).toBe("page");
	h.set([tip, toast("old")]);
	await settle();
	h.open(true);
	await settle();
	expect(layer("old")).toBe("page");
	expect(running.old).toBe(false);
	// The pointer leaving a covered card (the dialog opened under it) does not start its time again.
	card("old").querySelector(".card").dispatchEvent(new MouseEvent("mouseleave"));
	expect(running.old).toBe(false);
	h.open(false);
	await settle();
	expect([layer("old"), running.old]).toEqual(["page", true]);
});

test("a toast born while the dialog is open is above it and pressable; a suggestion waits in the page", async () => {
	const { h, pressed, running } = start();
	h.open(true);
	await settle();
	h.set([toast("new"), tip]);
	await settle();
	expect([layer("new"), layer("tip")]).toEqual(["outer body", "page"]);
	expect(card("new").parentElement.matches(":popover-open")).toBe(true);
	const act = card("new").querySelector<HTMLElement>(".act");
	act.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true }));
	act.click();
	await settle();
	expect(pressed).toEqual(["new"]);
	expect(h.isOpen()).toEqual([true, false]);
	expect(running.new).not.toBe(false);
	h.open(false);
	await settle();
	expect(layer("new")).toBe("page");
});

test("a toast that happens again while a dialog is open counts as born now", async () => {
	const { h, running } = start();
	h.set([toast("again", { count: 1 })]);
	await settle();
	h.open(true);
	await settle();
	expect(layer("again")).toBe("page");
	h.set([toast("again", { count: 2 })]);
	await settle();
	expect([layer("again"), running.again]).toEqual(["outer body", true]);
});

test("nested dialogs: each keeps its own cards, and a closing one hands them to the layer under it", async () => {
	const { h, running } = start();
	h.open(true);
	await settle();
	h.set([toast("a")]);
	await settle();
	h.open(true, true);
	await settle();
	h.set([toast("a"), toast("b")]);
	await settle();
	expect([layer("a"), layer("b"), running.a]).toEqual(["outer body", "inner body", false]);
	h.open(true, false);
	await settle();
	expect([layer("a"), layer("b"), running.a]).toEqual(["outer body", "outer body", true]);
});

test("each layer folds its own toasts past the limit", async () => {
	const { h } = start();
	const page = ["p1", "p2"].map((n) => toast(n));
	h.set(page);
	await settle();
	h.open(true);
	await settle();
	const modal = ["m1", "m2", "m3", "m4"];
	h.set([...page, ...modal.map((n) => toast(n))]);
	await settle();
	// Three of the four in the dialog, its own "+1 more" with them; the page's two are neither counted nor folded.
	expect(modal.map(layer)).toEqual(["not drawn", "outer body", "outer body", "outer body"]);
	expect([layer("p1"), layer("p2")]).toEqual(["page", "page"]);
	const rows = document.querySelectorAll('[data-corner-card="corner:more"]');
	expect(rows.length).toBe(1);
	expect(layer("corner:more")).toBe("outer body");
	rows[0].querySelector("button").click();
	await settle();
	expect(layer("m1")).toBe("outer body");
});

test("the screen that owns an open dialog goes away: its cards are back on the page", async () => {
	const { h } = start();
	h.open(true);
	await settle();
	h.set([toast("orphan")]);
	await settle();
	h.drop();
	await settle();
	expect(layer("orphan")).toBe("page");
});

// "Imagem copiada" floated at the edge of the full-screen viewer, and a toast raised under the command palette was
// hidden by it (#1541): a full-window cover that is not a dialog is a layer too.
test("a notice raised while a cover is open is born in it, and comes back to the page when it closes", async () => {
	const { cover } = await import("./cover.ts");
	const { followModals } = await import("./cornerLayers.ts");
	const { corner } = await import("./corner.svelte.ts");
	const stop = followModals();
	const node = document.body.appendChild(document.createElement("div"));
	const covering = cover(node);
	await Promise.resolve();
	const release = corner.claim("in-cover", "toast");
	expect(corner.layerOf("in-cover")).toBe(node);
	covering.destroy();
	await Promise.resolve();
	expect(corner.layerOf("in-cover")).toBeNull();
	release();
	stop();
	node.remove();
});
