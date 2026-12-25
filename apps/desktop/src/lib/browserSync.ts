/**
 * Frontend half of the embedded-browser lifecycle. The native child webview outlives this page (reload, HMR,
 * ⌘W/⌘⇧T), so two rules keep it exactly over its pane or hidden:
 *
 * - `reconcile`: on boot, close native views whose tab is gone; the rest stay parked until their `BrowserTab`
 *   measures itself.
 * - `browserSurface`: the browser's ADAPTER over the native-view core (`native/surface.ts`). The core owns the
 *   serialized open → place → release chain (always with the rect measured when the call *runs*, never a stale one;
 *   after `dispose` nothing can un-park the view again), the slot hole in the page, the loading strip and the
 *   reconciler; this file only says how a browser view is opened, placed and parked, and when it may open.
 *
 * No Tauri import: `invoke` is injected, so this is unit-testable.
 */

import { cutBoxes, overlayRects, onOverlays } from "./native/hit.ts";
import { nativeRect } from "./zoom.ts";
import { createNativeSurface, type NativeSurface, type SurfaceOptions } from "./native/surface.ts";

type Invoke = (cmd: string, args?: Record<string, unknown>) => Promise<unknown>;

/** Native views (tab ids) with no tab behind them. */
export const staleViews = (live: string[], tabIds: Iterable<string>): string[] => {
	const keep = new Set(tabIds);
	return live.filter((id) => !keep.has(id));
};

/** Close every native browser view whose tab no longer exists; returns the closed ids. */
export async function reconcile(invoke: Invoke, tabIds: Iterable<string>): Promise<string[]> {
	const live = (await invoke("browser_list")) as string[];
	const stale = staleViews(live, tabIds);
	await Promise.all(stale.map((tab) => invoke("browser_close", { tab }).catch(() => {})));
	return stale;
}

export interface BrowserSurfaceOptions {
	tab: string;
	invoke: Invoke;
	/** The pane the page stands in for. */
	slot: () => HTMLElement | undefined;
	/** Should the page be on screen right now (active tab)? A swipe or an overlay is the core's business. */
	shown: () => boolean;
	/** The page failed to load: it is parked behind the tab's own error screen, never a white rectangle. */
	failed?: () => boolean;
	/** URL to load when the view has to be created; empty = nothing to open yet. */
	url: () => string | undefined;
	onError: (e: unknown) => void;
	/** A load that never reported back in `stallMs`: the page's error screen. */
	onStall?: () => void;
	stallMs?: number;
}

/**
 * Windows and Linux draw the child webview ABOVE the page, so whatever floats over its pane has to be made room for.
 * A dialog, a menu, a list or the side peek is short lived and parks the view; tooltips are left out: parking the page
 * for each hover would blink it. A corner card or an edge hint may stay for minutes (the update card, a checklist), and
 * a parked page would be a blank tab for all that time, so the view shrinks beside it (`data-native-cover="cut"`).
 */
const aboveThePage = () => document.documentElement.classList.contains("opaque-window");

/** A view cut to less than this share of its pane is parked instead: a sliver of a page is no page. */
const LEAST_ROOM = 0.25;

function overlaid(r: DOMRect): boolean {
	const a = nativeRect({ x: r.left, y: r.top, w: r.width, h: r.height });
	return overlayRects('[role=tooltip], [data-native-cover="cut"]').some(
		(o) => o.x < a.x + a.w && a.x < o.x + o.w && o.y < a.y + a.h && a.y < o.y + o.h,
	);
}

/** The largest part of the pane beside every long lived card: for each one, the best of the four sides of it. */
function beside(pane: DOMRect) {
	let { left, top, right, bottom } = pane;
	for (const c of cutBoxes()) {
		if (c.left >= right || c.right <= left || c.top >= bottom || c.bottom <= top) continue;
		const sides = [
			{ left, top, right, bottom: c.top },
			{ left, top: c.bottom, right, bottom },
			{ left, top, right: c.left, bottom },
			{ left: c.right, top, right, bottom },
		];
		const area = (s: (typeof sides)[number]) => Math.max(0, s.right - s.left) * Math.max(0, s.bottom - s.top);
		({ left, top, right, bottom } = sides.reduce((best, s) => (area(s) > area(best) ? s : best)));
	}
	return { x: left, y: top, w: Math.max(0, right - left), h: Math.max(0, bottom - top) };
}

export function browserSurface(o: BrowserSurfaceOptions, opts?: SurfaceOptions): NativeSurface {
	let url = "";
	/** A tab being dragged: the panes take the drop, and a view above the page would swallow the drag. */
	let dragging = false;
	const covered = () => {
		const slot = aboveThePage() ? o.slot() : undefined;
		if (!slot) return false;
		const pane = slot.getBoundingClientRect();
		const room = beside(pane);
		return dragging || overlaid(pane) || room.w * room.h < pane.width * pane.height * LEAST_ROOM;
	};
	const surface = createNativeSurface(
		{
			kind: "browser",
			id: o.tab,
			slot: o.slot,
			visible: o.shown,
			rect: (pane) =>
				aboveThePage() ? beside(pane) : { x: pane.left, y: pane.top, w: pane.width, h: pane.height },
			extraHidden: () => !!o.failed?.() || covered(),
			// Created parked (a restored background tab never flashes over the UI), but only once there is a page to load.
			canOpen: () => {
				url = o.url() ?? "";
				return !!url;
			},
			// `browser_open` is idempotent in Rust (reuse + reposition), so calling it on every mount is safe and
			// re-adopts a view that survived a reload.
			open: (rect, visible) => o.invoke("browser_open", { tab: o.tab, url, ...rect, visible }),
			place: (rect, visible) => o.invoke("browser_bounds", { tab: o.tab, ...rect, visible }),
			// Hidden, not closed: the tab may only be re-parented (split/move). `closeTab` closes it.
			release: () => o.invoke("browser_park", { tab: o.tab }).catch(() => {}),
			focus: () => void o.invoke("browser_focus", { tab: o.tab }).catch(() => {}),
			onError: (e) => o.onError(e),
			onStall: o.onStall,
			stallMs: o.stallMs,
		},
		opts,
	);
	// macOS has the view under the page: nothing to follow there.
	if (!aboveThePage()) return surface;
	let was = "";
	const follow = () => {
		const slot = o.slot();
		const now = `${covered()} ${slot ? JSON.stringify(beside(slot.getBoundingClientRect())) : ""}`;
		if (was === now) return;
		was = now;
		void surface.sync();
	};
	const unfollow = onOverlays(follow);
	const drag = (on: boolean) => {
		if (dragging === on) return;
		dragging = on;
		follow();
	};
	const start = (e: DragEvent) => drag(!!e.dataTransfer?.types.includes("atlas/tab"));
	const end = () => drag(false);
	// `dragstart` in the bubble phase: the tab has set its data by then. A dragged tab that the drop removed never sends
	// `dragend`, so the next press ends it too.
	document.addEventListener("dragstart", start);
	document.addEventListener("dragend", end);
	document.addEventListener("drop", end);
	document.addEventListener("pointerdown", end, true);
	return {
		...surface,
		dispose: () => {
			unfollow();
			document.removeEventListener("dragstart", start);
			document.removeEventListener("dragend", end);
			document.removeEventListener("drop", end);
			document.removeEventListener("pointerdown", end, true);
			return surface.dispose();
		},
	};
}
