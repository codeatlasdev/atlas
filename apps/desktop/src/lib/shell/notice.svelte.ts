/**
 * What a corner notice says beyond the kit's queue: the thing it is about, how much of its time has passed, and an
 * Undo that answers. The kit keeps the queue and the timers (`toast.…`); this is only read by the cards.
 */
import { toast, type ToastAction, type ToastOptions } from "@codeatlasdev/ui";
import { SvelteMap } from "svelte/reactivity";

/** What happened, drawn when there is no face, logo or project to show (`VerbMark.svelte`). */
export type Verb = "removed" | "saved" | "copied" | "sent" | "added";

/** The mark on the left of a card: the thing itself first, the deed second, the tone's icon when neither is known. */
export interface Mark {
	verb?: Verb;
	crewmate?: { id: string; name: string; look?: unknown };
	agent?: string;
	/** A repo id: its own tile. */
	project?: string;
}

export const marks = new SvelteMap<string, Mark>();

/** `marked({ verb: "copied" }).success(text)`: the kit's toast, with its mark. */
export function marked(mark: Mark | Verb) {
	const of: Mark = typeof mark === "string" ? { verb: mark } : mark;
	const show = (tone: "success" | "info") => (message: string, o?: ToastOptions) => {
		const id = toast[tone](message, o);
		marks.set(id, of);
		return id;
	};
	return { success: show("success"), info: show("info") };
}

/** An Undo that the card answers: it shows `done` once `run` has worked. */
export interface UndoAction extends ToastAction {
	done: string;
	/** Resolving `false` says it failed and already said so: no answer, the card just leaves. */
	onClick: () => unknown;
}
export const undoAction = (label: string, done: string, onClick: UndoAction["onClick"]): UndoAction => ({
	label,
	done,
	onClick,
});

/** How long each card with a draining line has lived, held time left out: the line is drawn from here. */
const lives = new Map<string, { key: string; from: number; held: number | null }>();

function lifeOf(id: string, key: string) {
	let life = lives.get(id);
	// Said again (a new count or text): the kit starts its time over, and so does the line.
	if (life?.key !== key) lives.set(id, (life = { key, from: Date.now(), held: null }));
	return life;
}

/** Milliseconds of its time this card has used. */
export function elapsed(id: string, key: string): number {
	const life = lifeOf(id, key);
	return (life.held ?? Date.now()) - life.from;
}

export function hold(id: string) {
	const life = lives.get(id);
	if (life) life.held ??= Date.now();
}

export function release(id: string) {
	const life = lives.get(id);
	if (!life || life.held === null) return;
	life.from += Date.now() - life.held;
	life.held = null;
}

export function forget(id: string) {
	lives.delete(id);
	marks.delete(id);
}
