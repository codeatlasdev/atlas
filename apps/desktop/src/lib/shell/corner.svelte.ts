/**
 * The corner coordinator's state. Cards (`CornerCard.svelte`) claim a place while they are mounted; `plan` is
 * `planCorner` over the live claims and the user's choices, and every card draws only what the plan says.
 * Nothing here knows about the DOM.
 *
 * A card belongs to the layer that was on top when it was born: the page (`null`) or a modal. A modal that opens later
 * covers it; it never moves up. Each layer is planned on its own (`cornerLayers.ts` follows the dialogs).
 */
import { MAX_TOASTS, planCorner, type CardKind, type Claim } from "./cornerPlan.ts";

/** localStorage key of the user's choice for the Getting started card (kept from before the coordinator). */
const CHECKLIST_KEY = "atlas.checklistOpen";

function savedOpen(): boolean {
	try {
		return localStorage.getItem(CHECKLIST_KEY) !== "0";
	} catch {
		return true;
	}
}

/** How long the deck stays open after the pointer left its last card. */
export const DECK_LINGER_MS = 250;

/** A layer a card can live in: an open modal's element, or `null` for the page. */
export type Layer = HTMLElement | null;

class Corner {
	#seq = 0;
	/** How many live cards hold each id: a card that re-mounts claims before the old one releases. */
	#holds = new Map<string, number>();
	claims = $state<(Claim & { layer: Layer })[]>([]);
	/** The topmost open modal: the layer what happens now is born in. */
	modal = $state.raw<Layer>(null);
	checklistOpen = $state(savedOpen());
	checklistPinned = $state(false);
	toastsExpanded = $state(false);
	/** The pointer or the keyboard is on the toasts: the deck is open, and the time of every toast in it stops. */
	deckOpen = $state(false);
	crowded = $state(false);
	cramped = $state(false);
	/** The page's plan; the checklist and the suggestions only ever live there. */
	plan = $derived(this.planOf(null));

	planOf(layer: Layer) {
		return planCorner(
			this.claims.filter((c) => c.layer === layer),
			this,
		);
	}

	/** Cards nobody asked for wait in the page's layer, never over a modal. */
	#born = (kind: CardKind): Layer => (kind === "alert" || kind === "toast" ? this.modal : null);

	layerOf(id: string): Layer {
		return this.claims.find((c) => c.id === id)?.layer ?? null;
	}

	/** The card said something new (the same error again, a toast replaced by id): it counts as born now. */
	bump(id: string) {
		const c = this.claims.find((x) => x.id === id);
		if (c) c.layer = this.#born(c.kind);
	}

	/** A modal is gone: its cards go to the layer under it. */
	fold(from: Layer, to: Layer) {
		for (const c of this.claims) if (c.layer === from) c.layer = to;
		this.#settle();
	}

	/** Take a place in the corner; returns the release. A claim made later is newer. */
	claim(id: string, kind: CardKind): () => void {
		this.#holds.set(id, (this.#holds.get(id) ?? 0) + 1);
		if (!this.claims.some((c) => c.id === id))
			this.claims.push({ id, kind, seq: ++this.#seq, layer: this.#born(kind) });
		let released = false;
		return () => {
			if (released) return;
			released = true;
			const left = (this.#holds.get(id) ?? 1) - 1;
			if (left > 0) return this.#holds.set(id, left);
			this.#holds.delete(id);
			this.claims = this.claims.filter((c) => c.id !== id);
			this.#settle();
		};
	}

	/** The pin and the opened row only last while there is something to pin against or to fold. */
	#settle() {
		const toasts = this.claims.filter((c) => c.kind === "alert" || c.kind === "toast").length;
		if (toasts === 0) this.checklistPinned = false;
		if (toasts <= MAX_TOASTS) this.toastsExpanded = false;
	}

	/** Distance from the corner in the plan (0 = nearest); -1 when the card is not on screen. */
	slot(id: string, layer: Layer = this.layerOf(id)): number {
		return this.planOf(layer).order.indexOf(id);
	}

	/** The modals that hold cards: each folds its own toasts into its own "+N more" row. */
	layers = $derived([...new Set(this.claims.map((c) => c.layer))].filter((l) => l !== null));

	#on = new Set<string>();
	#closing: ReturnType<typeof setTimeout> | undefined;
	/** The person is on a toast, or left it. The space between two cards is not leaving. */
	reach(id: string, on: boolean) {
		if (on) this.#on.add(id);
		else if (!this.#on.delete(id)) return;
		clearTimeout(this.#closing);
		if (on) this.deckOpen = true;
		else if (!this.#on.size) this.#closing = setTimeout(() => (this.deckOpen = false), DECK_LINGER_MS);
	}

	shown(id: string): boolean {
		return this.slot(id) >= 0;
	}

	/**
	 * The checklist header. Folded by a toast: opens it over the toast (pinned). Closed by the user: opens it.
	 * Open and showing: closes it, which is the user's choice and survives toasts.
	 */
	toggleChecklist() {
		const collapsed = this.plan.checklist?.collapsed ?? false;
		if (!collapsed) {
			this.checklistOpen = false;
			this.checklistPinned = false;
		} else {
			this.checklistOpen = true;
			this.checklistPinned = this.plan.toasts.length > 0 || this.crowded;
		}
		try {
			localStorage.setItem(CHECKLIST_KEY, this.checklistOpen ? "1" : "0");
		} catch {
			// private mode: the choice lasts for the session
		}
	}

	toggleMore() {
		this.toastsExpanded = !this.toastsExpanded;
	}

	/** Tests: forget every claim and choice. */
	reset() {
		this.#holds.clear();
		this.claims = [];
		this.modal = null;
		this.checklistOpen = true;
		this.checklistPinned = false;
		this.toastsExpanded = false;
		this.#on.clear();
		clearTimeout(this.#closing);
		this.deckOpen = false;
		try {
			localStorage.removeItem(CHECKLIST_KEY);
		} catch {
			// nothing stored
		}
	}
}

export const corner = new Corner();
