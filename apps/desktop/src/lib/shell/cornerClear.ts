/**
 * Corner cards float over the bottom right of the window. A control that lives there (the terminal's "Jump to bottom")
 * lifts the column above itself while it is shown, so a toast never takes its clicks. A place that must show all of
 * itself (a chat) lifts it above its message box and leaves a band over that box for the cards. They never leave the
 * window's right edge nor its bottom half for the top: where a notice shows up is learned once. Apart from `cornerStack.ts` so that only the
 * chunks with such a control or place carry it.
 */
import { corner as coordinator } from "./corner.svelte.ts";
import { CORNER_GAP, CORNER_ID, CORNER_MARGIN, CORNER_WIDTH } from "./cornerStack.ts";

const lifts = new Map<Element, number>();
/** What the places ask for (`arrange`). */
let placeLift = 0;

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
	const lift = `${Math.max(0, placeLift, ...lifts.values())}px`;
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

/** The places that must show all of themselves. */
const places = new Set<HTMLElement>();
/** The lists open over a message box: the cards stand above them too, and the conversation keeps its height. */
const lists = new Set<HTMLElement>();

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
	/** The top of the highest card that stays until it is answered. */
	let staying = Infinity;
	for (const slot of column.querySelectorAll<HTMLElement>("[data-corner-card]:not([data-leaving])")) {
		const card = slot.firstElementChild as HTMLElement;
		width = Math.max(width, card.offsetWidth);
		if (card.dataset.kind !== "toast") staying = Math.min(staying, slot.offsetTop);
		top = Math.min(top, slot.offsetTop);
		bottom = Math.max(bottom, slot.offsetTop + slot.offsetHeight);
	}
	return width ? { width, height: bottom - top, staying: Math.max(0, bottom - staying) } : undefined;
}

const onScreen = (node: HTMLElement, r: DOMRect) =>
	r.width > 0 &&
	r.left < window.innerWidth &&
	r.right > 0 &&
	(node.checkVisibility?.({ visibilityProperty: true }) ?? true);

const threadOf = (node: HTMLElement) => node.querySelector<HTMLElement>("[data-corner-scroll]");
/** The message box of a place and what stands on it: the cards rest over it. */
const floorOf = (node: HTMLElement) => node.querySelector<HTMLElement>("[data-corner-floor]");
const roomOf = (node: HTMLElement) => parseFloat(node.style.getPropertyValue("--corner-room")) || 0;

/** Judged without the band the cards have now: a card that leaves must not be a reason to come back. */
function tooLow(node: HTMLElement): boolean {
	const thread = threadOf(node);
	return !!thread && thread.clientHeight + roomOf(node) < SUGGESTION_HEIGHT;
}

/** A band of `room` px over the message box of `node`. Its top does not move, so what is being read stays where it is. */
function setRoom(node: HTMLElement, room: number) {
	if (roomOf(node) !== room) node.style.setProperty("--corner-room", `${room}px`);
}

/**
 * How far up the column stands for the places on screen: in the corner when the cards fit beside each conversation,
 * else over the message box of the one they would cover. That one keeps a band free for the cards that stay (an error,
 * a suggestion, the checklist); one that leaves by itself floats, for a conversation that jumps twice is worse than a
 * line covered for a moment.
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
	placeLift = 0;
	let box: Box | undefined;
	if (size) {
		const right = window.innerWidth - CORNER_MARGIN;
		const left = right - size.width;
		const most = window.innerHeight - size.height - CORNER_MARGIN;
		const at = (lift: number): Box => {
			const bottom = window.innerHeight - Math.max(CORNER_MARGIN, lift);
			return { left, right, top: bottom - size.height, bottom };
		};
		box = at(Math.max(0, ...lifts.values()));
		// Over the lowest message box in the way, then over the one of a pane above it if the cards reach that too.
		const floors = shown
			.map(({ node, r }) => ({ ...words(r), top: floorOf(node)?.getBoundingClientRect().top ?? r.bottom }))
			.sort((a, b) => b.bottom - a.bottom);
		for (const floor of floors) {
			if (!meets(floor, box)) continue;
			// Never out of the window: over a box that fills its pane they have to cover something.
			placeLift = Math.max(0, Math.min(most, window.innerHeight - floor.top + CORNER_GAP));
			box = at(Math.max(placeLift, ...lifts.values()));
		}
	}
	for (const node of places) {
		const r = shown.find((s) => s.node === node)?.r;
		const floor = floorOf(node)?.getBoundingClientRect().top;
		const top = box && size?.staying ? box.bottom - size.staying : undefined;
		const covers = r && floor !== undefined && top !== undefined && top < floor && meets(words(r), box!);
		setRoom(node, covers ? Math.round(floor - top) : 0);
	}
	for (const list of lists) {
		const r = list.getBoundingClientRect();
		if (!box || !meets(r, box)) continue;
		const most = window.innerHeight - (box.bottom - box.top) - CORNER_MARGIN;
		placeLift = Math.max(placeLift, Math.min(most, window.innerHeight - r.top + CORNER_GAP));
	}
	apply();
}

/** Svelte attachment for a list that opens over a message box and is drawn in the page, under the cards. */
export function overBox(node: HTMLElement) {
	lists.add(node);
	const ro = new ResizeObserver(arrange);
	ro.observe(node);
	arrange();
	return () => {
		ro.disconnect();
		lists.delete(node);
		arrange();
	};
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
 * Svelte action: sets `--corner-room` on `node`, the height over its message box the corner's cards stand in; 0 when they fit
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
		// It grows with what is written, and with a card that waits for the person.
		const floor = floorOf(node);
		if (floor) ro.observe(floor);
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
