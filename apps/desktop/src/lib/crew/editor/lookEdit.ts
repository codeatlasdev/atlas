/**
 * The pure edits of the look editor: what changing a piece, painting a slot or applying a kit does to a look, whether two
 * looks are the same, and the undo/redo history of a dialog session. No DOM and no runes, so the rules are tested alone.
 */
import {
	PAINT_SLOTS,
	withPaint,
	type CrewmateLook,
	type Paint,
	type PaintPart,
	type PaintSlot,
} from "#lib/crew/look.ts";
import type { ROLE_KITS } from "#lib/crew/lookLabels.ts";

/** The pieces that take a main and an accent colour, in the order the editor lists them. */
export const PAINT_PARTS: readonly PaintPart[] = ["hat", "face", "tool", "outfit"];

/** The main and the accent slot of a piece. */
export const slotsOf = (part: PaintPart): [main: PaintSlot, accent: PaintSlot] => [part, `${part}_accent`];

/** `look` with `paint` replaced; the field is left out (not `undefined`) when nothing is painted, as hostd stores it. */
export function withPaintOf(look: CrewmateLook, paint: Paint | undefined): CrewmateLook {
	const { paint: _old, ...rest } = look;
	return paint ? { ...rest, paint } : rest;
}

/** `look` with `slot` painted `hex`, or back to its piece's own colour when `hex` is `null`. */
export function repaint(look: CrewmateLook, slot: PaintSlot, hex: string | null): CrewmateLook {
	return withPaintOf(look, withPaint(look.paint, slot, hex));
}

/**
 * A one-click kit over `look`. It brings its pieces in their own colours, so the paint of hat, outfit, tool and face is
 * cleared (a gold crown painted for the last hat must not tint the captain's bicorne); the eyes' and cheeks' colours are
 * the crewmate's and stay. A kit may set the body colour and eye style too (the ducks do); otherwise those stay as they are.
 */
export function applyKit(look: CrewmateLook, kit: (typeof ROLE_KITS)[number]["kit"]): CrewmateLook {
	let paint = look.paint;
	for (const part of PAINT_PARTS) for (const slot of slotsOf(part)) paint = withPaint(paint, slot, null);
	return withPaintOf({ ...look, ...kit }, paint);
}

/** Whether two looks draw the same crewmate: every field, and every painted slot (key order is irrelevant). */
export function sameLook(a: CrewmateLook, b: CrewmateLook): boolean {
	if (
		a.color !== b.color ||
		a.eyes !== b.eyes ||
		a.hat !== b.hat ||
		a.tool !== b.tool ||
		a.outfit !== b.outfit ||
		a.face !== b.face
	)
		return false;
	return PAINT_SLOTS.every((s) => a.paint?.[s] === b.paint?.[s]);
}

/** Edits of one kind closer together than this fold into one undo step (arrow keys, a colour picker being dragged). */
export const COALESCE_MS = 700;

/** The looks before (`past`, last = most recent) and after (`future`, last = next) the one being edited. */
export interface LookHistory {
	past: readonly CrewmateLook[];
	future: readonly CrewmateLook[];
	/** Kind of the last recorded edit, and when: the next edit of the same kind in time joins it. */
	lastKey: string | null;
	lastAt: number;
}

export const emptyHistory = (): LookHistory => ({ past: [], future: [], lastKey: null, lastAt: 0 });

/**
 * Note an edit about to be made to `before`. `key` names the kind (`piece:hat`, `paint:hat`): consecutive edits of one
 * key within [`COALESCE_MS`] share the step recorded by the first, so undo goes back to before the burst, not by one arrow
 * press. A new edit forgets what was undone.
 */
export function record(h: LookHistory, before: CrewmateLook, key: string | null, now: number): LookHistory {
	const joins = key !== null && key === h.lastKey && now - h.lastAt < COALESCE_MS && h.past.length > 0;
	return {
		past: joins ? h.past : [...h.past, before],
		future: [],
		lastKey: key,
		lastAt: now,
	};
}

/** The look one step back (and the history to keep), or `null` when there is nothing to undo. */
export function undo(
	h: LookHistory,
	current: CrewmateLook,
): { history: LookHistory; look: CrewmateLook } | null {
	const look = h.past.at(-1);
	if (!look) return null;
	return {
		look,
		history: { past: h.past.slice(0, -1), future: [...h.future, current], lastKey: null, lastAt: 0 },
	};
}

/** The look one step forward (and the history to keep), or `null` when there is nothing to redo. */
export function redo(
	h: LookHistory,
	current: CrewmateLook,
): { history: LookHistory; look: CrewmateLook } | null {
	const look = h.future.at(-1);
	if (!look) return null;
	return {
		look,
		history: { past: [...h.past, current], future: h.future.slice(0, -1), lastKey: null, lastAt: 0 },
	};
}
