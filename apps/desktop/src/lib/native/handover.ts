/**
 * What is on screen stays until what replaces it has landed (`surface.ts`, adapters with `handover`: the macOS
 * terminals, whose views all sit below the page and are raised as they land).
 *
 * A switch of tab or project, a split, a merge and a pane taking over from a closed one change the DOM in one frame,
 * while the native view that fills the new slot needs a draw and an IPC round trip. Parking the old view at once and
 * opening the new hole only on landing showed an empty pane every time. So: a view is not parked, shrunk, moved or
 * closed while another is on its way over the area it covers, and the arriving slot is see-through at once when views
 * on screen already cover it. {@link BOUND_MS} bounds both: a view that cannot draw leaves no other program on screen.
 *
 * Only a view with nowhere it covers yet (new, parked) or one that only grows is "arriving": neither ever waits, so two
 * views cannot wait for each other.
 */

/** A view's box in viewport CSS px. */
export interface Box {
	left: number;
	top: number;
	right: number;
	bottom: number;
}

export interface HandoverClock {
	/** The page's other effects and observers of one change have run. */
	frame: () => Promise<unknown>;
	after: (ms: number) => Promise<unknown>;
}

/** The longest an old view waits for its replacement. */
export const BOUND_MS = 500;

const after = (ms: number) => {
	const { promise, resolve } = Promise.withResolvers<void>();
	setTimeout(resolve, ms);
	return promise;
};
const pageClock: HandoverClock = {
	// A hidden window runs no animation frames: the timer ends the wait there.
	frame: () => {
		const { promise, resolve } = Promise.withResolvers<unknown>();
		requestAnimationFrame(resolve);
		void after(100).then(resolve);
		return promise;
	},
	after,
};
let clock = pageClock;

interface Arrival {
	box: Box;
	over: PromiseWithResolvers<void>;
	/** The old views were let go without it: close the hole it borrowed. */
	late: () => void;
}
/** Views on screen, by kind and id: a view may outlive its surface and be taken over by the next one of its id. */
const onScreen = new Map<string, Box>();
const arriving = new Map<object, Arrival>();

/** Tests: a clean slate and a clock driven by hand. */
export function resetHandover(with_: HandoverClock = pageClock) {
	onScreen.clear();
	arriving.clear();
	clock = with_;
}

const overlaps = (a: Box, b: Box) =>
	a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom;

/** `outer` holds `inner`, a pixel of rounding aside. */
export const contains = (outer: Box, inner: Box) =>
	outer.left <= inner.left + 1 &&
	outer.top <= inner.top + 1 &&
	outer.right >= inner.right - 1 &&
	outer.bottom >= inner.bottom - 1;

/** What may show between two views and still count as covered: a split's divider, the paddings, a second tab strip.
 *  The underlay (the card colour) shows there for the frame or two until the arriving view lands. */
const GAP = 64;

/** Is `target` under views on screen, gaps aside? */
export function covered(target: Box): boolean {
	let rest = [target];
	for (const box of onScreen.values()) {
		rest = rest.flatMap((r) => {
			if (!overlaps(r, box)) return [r];
			const top = Math.max(r.top, box.top);
			const bottom = Math.min(r.bottom, box.bottom);
			return [
				{ ...r, bottom: box.top },
				{ ...r, top: box.bottom },
				{ left: r.left, right: box.left, top, bottom },
				{ left: box.right, right: r.right, top, bottom },
			].filter((p) => p.right - p.left > 1 && p.bottom - p.top > 1);
		});
	}
	return (
		onScreen.size > 0 &&
		rest.every((r) => r.right - r.left <= GAP || r.bottom - r.top <= GAP) &&
		[...onScreen.values()].some((box) => overlaps(box, target))
	);
}

/** Where the view `key` is on screen. */
export const viewAt = (key: string): Box | undefined => onScreen.get(key);

export function arrive(who: object, box: Box, late: () => void) {
	const a = arriving.get(who);
	if (a) a.box = box;
	else arriving.set(who, { box, late, over: Promise.withResolvers() });
}

/** `who` is not on its way any more (it landed, was hidden or failed). */
export function stopArriving(who: object) {
	arriving.get(who)?.over.resolve();
	arriving.delete(who);
}

/** The view `key` is on screen at `box`, placed by `who`. */
export function landedAt(who: object, key: string, box: Box) {
	onScreen.set(key, box);
	stopArriving(who);
}

/** The view `key` left the screen: parked or closed. */
export const forgetView = (key: string) => void onScreen.delete(key);

/** Resolves once nothing is still on its way over `box`, or after {@link BOUND_MS}. */
export async function clearToLeave(who: object, box: Box): Promise<void> {
	await clock.frame();
	const waiting = [...arriving].filter(([o, a]) => o !== who && overlaps(a.box, box));
	if (!waiting.length) return;
	let late = true;
	await Promise.race([
		Promise.all(waiting.map(([, a]) => a.over.promise)).then(() => (late = false)),
		clock.after(BOUND_MS),
	]);
	if (late) for (const [o, a] of waiting) if (arriving.get(o) === a) a.late();
}

/** `clearToLeave` for the view `key`, whose surface is gone (the reconciler parks or closes it). */
export async function viewClearToLeave(who: object, key: string): Promise<void> {
	const box = onScreen.get(key);
	if (box) await clearToLeave(who, box);
}
