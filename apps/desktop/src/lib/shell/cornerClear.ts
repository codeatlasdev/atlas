/**
 * Corner cards float over the bottom right of the window. A control that lives there (the terminal's "Jump to bottom")
 * lifts the column above itself while it is shown, so a toast never takes its clicks. A place that must show all of
 * itself (a chat) instead leaves a band under its content for the cards. Apart from `cornerStack.ts` so that only the
 * chunks with such a control or place carry it.
 */
import { corner as coordinator } from "./corner.svelte.ts";
import { CORNER_GAP, CORNER_ID, CORNER_MARGIN, CORNER_WIDTH } from "./cornerStack.ts";

const lifts = new Map<Element, number>();

/** How far from the window's bottom the column has to start to stay above `r`; 0 when it does not reach it. */
function liftFor(r: DOMRect): number {
	const reached =
		r.width > 0 &&
		r.left < window.innerWidth &&
		r.right > window.innerWidth - CORNER_MARGIN - CORNER_WIDTH &&
		r.top > window.innerHeight / 2;
	return reached ? window.innerHeight - r.top + CORNER_GAP : 0;
}

function apply() {
	const column = document.getElementById(CORNER_ID);
	const lift = `${Math.max(0, ...lifts.values())}px`;
	if (!column || column.style.getPropertyValue("--corner-lift") === lift) return;
	column.style.setProperty("--corner-lift", lift);
	// The cards moved without a node changing: the hit map has to be told.
	document.dispatchEvent(new Event("cardsmoved"));
}

/** Svelte action. `shown` is false while the control's pane is not the visible one (it keeps its box then). */
export function keepClearOfCorner(node: HTMLElement, shown: boolean) {
	const measure = () => {
		lifts.set(node, shown ? liftFor(node.getBoundingClientRect()) : 0);
		apply();
	};
	// The pane resizing moves the control without resizing it; a message box grows without its pane changing.
	const ro = new ResizeObserver(measure);
	ro.observe(node.parentElement!);
	ro.observe(node);
	window.addEventListener("resize", measure);
	measure();
	return {
		update(next: boolean) {
			shown = next;
			measure();
		},
		destroy() {
			ro.disconnect();
			window.removeEventListener("resize", measure);
			lifts.delete(node);
			apply();
		},
	};
}

/** The widest a chat's centred column is: cards beside it, in a wide pane, cover nothing. */
const COLUMN_WIDTH = 776;

/** The height of a suggestion with its two actions, and three lines of the conversation under it. */
const SUGGESTION_HEIGHT = 150 + 72;

/** The places that must show all of themselves, and what to call when each goes. */
const places = new Set<HTMLElement>();

interface Box {
	left: number;
	right: number;
	top: number;
	bottom: number;
}
const meets = (a: Box, b: Box) =>
	a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top;

/** The centred column of a place: what is read and written in it. */
function words(r: DOMRect): Box {
	const width = Math.min(r.width, COLUMN_WIDTH);
	const left = r.left + (r.width - width) / 2;
	return { left, right: left + width, top: r.top, bottom: r.bottom };
}

/** The size of the cards that are up, as they rest: not as one on its way in or out is painted. */
function cardsIn(column: HTMLElement) {
	let width = 0;
	let top = Infinity;
	let bottom = 0;
	for (const slot of column.querySelectorAll<HTMLElement>("[data-corner-card]:not([data-leaving])")) {
		width = Math.max(width, (slot.firstElementChild as HTMLElement).offsetWidth);
		top = Math.min(top, slot.offsetTop);
		bottom = Math.max(bottom, slot.offsetTop + slot.offsetHeight);
	}
	return width ? { width, height: bottom - top } : undefined;
}

const onScreen = (node: HTMLElement, r: DOMRect) =>
	r.width > 0 &&
	r.left < window.innerWidth &&
	r.right > 0 &&
	(node.checkVisibility?.({ visibilityProperty: true }) ?? true);

const threadOf = (node: HTMLElement) => node.querySelector<HTMLElement>("[data-corner-scroll]");
const roomOf = (node: HTMLElement) => parseFloat(node.style.getPropertyValue("--corner-room")) || 0;

/** Judged without the band the cards have now: a card that leaves must not be a reason to come back. */
function tooLow(node: HTMLElement): boolean {
	const thread = threadOf(node);
	return !!thread && thread.clientHeight + roomOf(node) < SUGGESTION_HEIGHT;
}

/** A band of `room` px at the top of `node`. What is being read in it stays where it is on screen. */
function setRoom(node: HTMLElement, room: number) {
	const was = roomOf(node);
	if (was === room) return;
	const scroller = threadOf(node);
	const read = scroller?.scrollTop ?? 0;
	node.style.setProperty("--corner-room", `${room}px`);
	// The view's top moved, its bottom did not: scrolling by as much leaves every line in place.
	if (scroller) scroller.scrollTop = read + room - was;
}

/**
 * Where the column stands for every place on screen: at the window's corner when the cards fit beside each
 * conversation, else at the top of the rightmost one they would cover, which keeps a band free for them.
 */
function arrange() {
	const column = document.getElementById(CORNER_ID);
	if (!column) return;
	const shown = [...places]
		.map((node) => ({ node, r: node.getBoundingClientRect() }))
		.filter(({ node, r }) => onScreen(node, r));
	// Judged by the width of a card, not by what is up: folding the checklist must not be a reason to open it again.
	const edge = window.innerWidth - CORNER_MARGIN - CORNER_WIDTH;
	const under = shown.filter(({ r }) => words(r).right > edge);
	coordinator.crowded = under.length > 0;
	coordinator.cramped = under.some(({ node }) => tooLow(node));
	const size = shown.length ? cardsIn(column) : undefined;
	const lift = Math.max(CORNER_MARGIN, ...lifts.values());
	let host: DOMRect | undefined;
	if (size) {
		const right = window.innerWidth - CORNER_MARGIN;
		const bottom = window.innerHeight - lift;
		const corner = { left: right - size.width, right, top: bottom - size.height, bottom };
		for (const { r } of shown) if (meets(words(r), corner) && (!host || r.right > host.right)) host = r;
	}
	const at = host
		? { top: `${host.top}px`, right: `${Math.max(0, window.innerWidth - host.right)}px` }
		: { top: "", right: "" };
	if (
		column.style.getPropertyValue("--corner-top") !== at.top ||
		column.style.getPropertyValue("--corner-right") !== at.right
	) {
		column.style.setProperty("--corner-top", at.top);
		column.style.setProperty("--corner-right", at.right);
		column.toggleAttribute("data-corner-top", !!host);
		document.dispatchEvent(new Event("cardsmoved"));
	}
	const placed = host &&
		size && {
			left: host.right - CORNER_MARGIN - size.width,
			right: host.right - CORNER_MARGIN,
			top: host.top + CORNER_MARGIN,
			bottom: host.top + CORNER_MARGIN + size.height,
		};
	for (const node of places) {
		const r = shown.find((s) => s.node === node)?.r;
		setRoom(node, placed && r && meets(words(r), placed) ? placed.bottom - r.top + CORNER_GAP : 0);
	}
}

let cards: { ro: ResizeObserver; mo: MutationObserver; column: HTMLElement } | undefined;
/** Hears the column: a card that comes, grows or leaves. */
function watchColumn() {
	const column = document.getElementById(CORNER_ID);
	if (!column || cards?.column === column) return;
	cards?.ro.disconnect();
	cards?.mo.disconnect();
	const ro = new ResizeObserver(arrange);
	// A card that left takes no size from the column with it.
	const mo = new MutationObserver(arrange);
	ro.observe(column);
	mo.observe(column, { childList: true, subtree: true, attributeFilter: ["data-leaving"] });
	cards = { ro, mo, column };
}

/**
 * Svelte action: sets `--corner-room` on `node`, the height at its top the corner's cards stand in; 0 when they fit
 * beside it. Nothing under the person's fingers moves when a card comes or goes. `hasThread`: the conversation is drawn
 * (its first message came), so that its height is watched.
 */
export function makeRoomForCorner(node: HTMLElement, _hasThread?: boolean) {
	places.add(node);
	watchColumn();
	const ro = new ResizeObserver(() => (watchColumn(), arrange()));
	const watchThread = () => {
		const thread = threadOf(node);
		if (thread) ro.observe(thread);
	};
	watchThread();
	ro.observe(node);
	ro.observe(node.parentElement!);
	// A tab or a space that is shown or hidden changes no size.
	const mo = new MutationObserver(arrange);
	for (const holder of [node.closest(".pane"), node.closest(".space-layer")])
		if (holder) mo.observe(holder, { attributeFilter: ["class", "data-role"] });
	window.addEventListener("resize", arrange);
	arrange();
	return {
		update(_hasThread?: boolean) {
			watchThread();
			arrange();
		},
		destroy() {
			ro.disconnect();
			mo.disconnect();
			places.delete(node);
			if (!places.size) window.removeEventListener("resize", arrange);
			arrange();
		},
	};
}
