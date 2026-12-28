// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** Seen in the app (case 8 of app-run-2): the Getting started card drawn over a toast, taking no room of its own. */
import "../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { cornerFlow, requestFlip } from "./cornerMotion.ts";
import { COLUMN_CLASS, CORNER_ID } from "./cornerStack.ts";

afterEach(() => (document.body.innerHTML = ""));

function column() {
	const host = Object.assign(document.createElement("div"), { id: CORNER_ID, className: COLUMN_CLASS });
	document.body.append(host);
	return host;
}
/** A card resting `top` px down the column, 44 tall; what it was told to glide from is recorded. */
function card(host, top) {
	const slot = document.createElement("div");
	slot.setAttribute("data-corner-card", "c");
	const at = { top, glides: [] };
	Object.defineProperties(slot, { offsetTop: { get: () => at.top }, offsetHeight: { value: 44 } });
	slot.animate = (frames) => (at.glides.push(frames[0].transform), {});
	slot.getAnimations = () => [];
	const body = document.createElement("div");
	slot.append(body);
	host.append(slot);
	return { slot, body, at };
}

test("a card that comes back while it was leaving takes its room again", () => {
	const { slot, body } = card(column(), 0);
	cornerFlow(body, { out: true });
	cornerFlow(body);
	expect(slot.hasAttribute("data-leaving")).toBe(false);
	expect(slot.style.position).toBe("");
	expect(slot.style.pointerEvents).toBe("");
});

test("in a column hung from the top, a card that did not move on screen does not glide", async () => {
	const host = column();
	host.setAttribute("data-corner-top", "");
	let height = 44;
	Object.defineProperty(host, "offsetHeight", { get: () => height });
	const first = card(host, 0);
	const flip = async () => (requestFlip(), await Promise.resolve());
	await flip();
	// One more card under it: the column grows downward.
	height = 96;
	await flip();
	expect(first.at.glides).toEqual([]);
	// It moved down 52 px: it starts where it was.
	first.at.top = 52;
	await flip();
	expect(first.at.glides).toEqual(["translateY(-52px)"]);
});
