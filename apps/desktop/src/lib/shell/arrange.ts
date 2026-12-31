/** Moving a project in the strip: by drag, by key and from its menu. Loaded when one of them begins. */
import { api, type ProjectView } from "#lib/api.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { tick } from "svelte";

type Row = Pick<ProjectView, "id" | "pinned">;

/**
 * The list with `id` at `to`, its place among the others. The pinned ones come first, so its place says whether it is
 * pinned; between the last pinned and the first of the rest it stays what it was.
 */
export function arranged(
	list: readonly Row[],
	id: string,
	to: number,
): { pinned: string[]; others: string[] } {
	const it = list.find((p) => p.id === id);
	const rest = list.filter((p) => p.id !== id);
	const pinned = rest.filter((p) => p.pinned).length;
	const inside = to < pinned || (to === pinned && !!it?.pinned);
	const ids = rest.map((p) => p.id);
	ids.splice(to, 0, id);
	const cut = pinned + (inside ? 1 : 0);
	return { pinned: ids.slice(0, cut), others: ids.slice(cut) };
}

/** Put the project at `to` of `shown`, what the strip shows. The others keep their order after it. */
export async function moveProject(shown: readonly ProjectView[], id: string, to: number): Promise<void> {
	const at = shown.findIndex((p) => p.id === id);
	if (at < 0 || to < 0 || to >= shown.length || at === to) return;
	const { pinned, others } = arranged(shown, id, to);
	const seen = new Set([...pinned, ...others]);
	const hidden = store.sorted.filter((p) => !p.parent && !seen.has(p.id)).map((p) => p.id);
	const place = new Map([...pinned, ...others, ...hidden].map((id, i) => [id, i]));
	// On screen at once: the list that comes back says the same.
	store.projects = store.projects.map((p) =>
		place.has(p.id) ? { ...p, order: place.get(p.id)!, pinned: pinned.includes(p.id) } : p,
	);
	await store.run("arrange", () =>
		api.arrange(pinned, [...others, ...hidden]).catch((e) => {
			// Not kept: back to the order that is.
			void store.refresh();
			throw e;
		}),
	);
}

/** ⌥⇧ and an arrow on the tab at `from` of `line`; the focus goes with it. */
export async function moveByKey(line: HTMLElement, from: number, to: number) {
	const id = shell.spaceIds[from]!;
	void moveProject(shell.spaces, id, to);
	await tick();
	line.querySelectorAll<HTMLElement>("[role=tab]")[shell.spaceIds.indexOf(id)]?.focus();
}

/** Less than this is a press, not a drag. */
const SLOP = 5;
/** So close to an end of the line, it scrolls. */
const EDGE = 24;

/** Follow the pointer that went down on `tab`, one of the tabs of `line`; `drop` gets the place it was left at. */
export function dragTab(down: PointerEvent, tab: HTMLElement, line: HTMLElement, drop: (to: number) => void) {
	// The servers after them keep their places.
	const tabs = [...line.querySelectorAll<HTMLElement>("[role=tab]:not([data-server])")];
	const from = tabs.indexOf(tab);
	if (from < 0 || tabs.length < 2) return;
	const middles = tabs.map((t) => t.offsetLeft + t.offsetWidth / 2);
	/** What the others move by to make room. */
	const step = tab.offsetWidth + (parseFloat(getComputedStyle(line).columnGap) || 0);
	const scrolled = line.scrollLeft;
	const over = new AbortController();
	const on = { signal: over.signal };
	let x = down.clientX;
	let to = from;
	let moving = false;
	let frame = 0;

	function place() {
		const by = x - down.clientX + line.scrollLeft - scrolled;
		tab.style.transform = `translateX(${by}px) scale(1.08)`;
		const middle = middles[from]! + by;
		to = middles.filter((at, i) => i !== from && at < middle).length;
		tabs.forEach((t, i) => {
			if (i === from) return;
			const shift = i > from && i <= to ? -step : i < from && i >= to ? step : 0;
			t.style.transform = shift ? `translateX(${shift}px)` : "";
		});
	}
	function scroll() {
		const { left, right } = line.getBoundingClientRect();
		const by = x < left + EDGE ? -6 : x > right - EDGE ? 6 : 0;
		if (by) {
			line.scrollBy({ left: by, behavior: "instant" });
			place();
		}
		frame = requestAnimationFrame(scroll);
	}
	function end(drops: boolean) {
		over.abort();
		cancelAnimationFrame(frame);
		if (!moving) return;
		delete line.dataset.moving;
		delete tab.dataset.held;
		for (const t of tabs) t.style.transform = "";
		// The release is a click on the tab too: this one moved it and opens nothing.
		const click = (e: Event) => (e.stopPropagation(), e.preventDefault());
		addEventListener("click", click, { capture: true, once: true });
		setTimeout(() => removeEventListener("click", click, { capture: true }));
		if (drops && to !== from) drop(to);
	}

	addEventListener(
		"pointermove",
		(e) => {
			if (e.pointerId !== down.pointerId) return;
			x = e.clientX;
			if (!moving) {
				if (Math.abs(x - down.clientX) < SLOP) return;
				moving = true;
				line.dataset.moving = "";
				tab.dataset.held = "";
				frame = requestAnimationFrame(scroll);
			}
			place();
		},
		on,
	);
	addEventListener("pointerup", (e) => e.pointerId === down.pointerId && end(true), on);
	addEventListener("pointercancel", () => end(false), on);
	addEventListener("blur", () => end(false), on);
	addEventListener(
		"keydown",
		(e) => {
			if (e.key !== "Escape" || !moving) return;
			e.preventDefault();
			e.stopPropagation();
			end(false);
		},
		{ ...on, capture: true },
	);
}
