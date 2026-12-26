/**
 * Space pager: places the space layers for the frames of the native swipe engine (`swipe_engine.rs`). Only a swipe
 * slides, the finger driving it: a switch by click, keyboard or history is instant (`shell.svelte.ts`), since a native
 * view cannot follow a layer in flight and left the terminal empty for the whole slide.
 *
 * The engine is the only source of truth for motion and decisions (claim, 1:1 tracking, rubber band, release
 * decision, critically damped settle). It stamps every frame and decision with a generation
 * (`seq`, one per gesture) and this module only
 *
 *  - writes `transform` on the mounted layers for each frame (no Svelte state, no animations, no timers),
 *  - applies each commit exactly once (`seq` guard + `shell.commitSpace` is itself idempotent),
 *  - lets Svelte apply the committed selection before dropping the end pose at rest.
 *
 *   amount  fraction of the content width the *origin* layer has moved toward `dir` (+1 = next). The origin
 *           sits at `-amount·W`, the neighbour in the direction of travel at `(dir - amount)·W`. A gesture that
 *           preempts a settle is rebased by the engine on the page being settled to: the origin is simply
 *           whatever is selected when the new generation begins.
 */

import { drewRide, markRide, restRide, unmarkRide } from "#lib/native/ride.ts";

export type Dir = 1 | -1;

export interface FrameMsg {
	zone: string;
	id?: string;
	seq: number;
	amount: number;
	stage: "track" | "settle" | "rest";
}

export interface CommitMsg {
	zone: string;
	id?: string;
	seq: number;
	dir: number;
}

export interface PagerHost {
	/** Layer elements keyed by space id (current + neighbours that are mounted). */
	layer(id: string): HTMLElement | undefined;
	/** Width of the pager viewport in CSS px. */
	width(): number;
	/** Space ids by sidebar order, and the active one. */
	ids(): string[];
	active(): string | null;
	/** Switch the selection to `id` right now (no animation of its own). */
	commit(id: string): void;
	/** Flip per-gesture state: natives parked, `keep` layers mounted and unhidden. Never called per frame. */
	moving(on: boolean, keep?: string[]): void;
	/** Resolves once Svelte has applied the pending state (after `commit`). */
	flush(): Promise<void>;
}

export interface Placement {
	id: string;
	/** Translation in CSS px. */
	x: number;
}

/** Neighbour of `id` in the sidebar order, wrapping; null with fewer than two spaces. */
function around(ids: string[], id: string, dir: Dir): string | null {
	const i = ids.indexOf(id);
	return i < 0 || ids.length < 2 ? null : (ids[(i + dir + ids.length) % ids.length] ?? null);
}

/**
 * Where each layer goes for an engine `amount` relative to `origin`: the origin at `-amount·W`, the neighbour in the
 * direction of `amount` at `(dir - amount)·W`. At rest only the origin. Pure.
 */
export function place(origin: string, amount: number, ids: string[], w: number): Placement[] {
	const out: Placement[] = [{ id: origin, x: -amount * w }];
	if (amount === 0) return out;
	const dir: Dir = amount > 0 ? 1 : -1;
	const inc = around(ids, origin, dir);
	if (inc) out.push({ id: inc, x: (dir - amount) * w });
	return out;
}

/**
 * A pager holding a pose (layers offset, natives parked) with no frame for this long has lost the end of its
 * gesture. The engine settles in 350 ms and releases a silent finger after 400 ms, so a healthy gesture never gets
 * near it; when one does, the pager lets go of its pose on its own and the page is simply on a page.
 */
export const PAGER_WATCHDOG_MS = 2000;

class Pager {
	#host: PagerHost | null = null;
	/** Generation being drawn, and the layers it moved (to release the ones a heading flip leaves). */
	#seq = 0;
	#origin: string | null = null;
	#moved = new Set<string>();
	#active = false;
	/** Page width of the current gesture, read once when it starts: a read per frame lays out a dirty page. */
	#width = 0;
	/** What the host was last told it must keep mounted (`moving(true, …)`): told again only when it changes. */
	#told = "";
	/** Highest generation whose decision was applied. */
	#applied = 0;
	#watchdog: ReturnType<typeof setTimeout> | undefined;

	get active() {
		return this.#active;
	}

	/** Layers the current gesture keeps on screen (empty at rest). */
	get kept(): string[] {
		return this.#active && this.#told ? this.#told.split("\u0000") : [];
	}

	attach(host: PagerHost) {
		this.#host = host;
		// A fresh mount (or HMR) starts clean; the engine's generations only ever grow, so 0 accepts all.
		this.#seq = this.#applied = 0;
		this.#moved.clear();
		return () => {
			this.#abort();
			this.#host = null;
		};
	}

	/** One engine frame of the space zone. Frames of an older generation are dropped. */
	frame(m: FrameMsg) {
		const h = this.#host;
		if (!h || m.seq < this.#seq) return;
		if (m.seq > this.#seq) this.#begin(m.seq);
		if (!this.#origin) return;
		if (m.stage === "rest") return void this.#rest(m.seq);
		const ids = h.ids();
		const next = place(this.#origin, m.amount, ids, this.#width);
		const keep = new Set(next.map((p) => p.id));
		for (const id of this.#moved) if (!keep.has(id)) this.#release(id);
		for (const p of next) {
			const el = h.layer(p.id);
			if (!el) continue;
			el.style.transform = `translate3d(${p.x}px,0,0)`;
			const offset = Math.round(p.x / this.#width + m.amount) || 0;
			markRide(el, { zone: "space", id: null, seq: m.seq, offset });
			this.#moved.add(p.id);
		}
		drewRide({ zone: "space", id: null, seq: m.seq, amount: m.amount });
		const told = [...keep].join("\u0000");
		if (!this.#active || told !== this.#told) {
			this.#told = told;
			h.moving(true, [...keep]);
		}
		this.#active = true;
		clearTimeout(this.#watchdog);
		this.#watchdog = setTimeout(() => this.#expire(m.seq), PAGER_WATCHDOG_MS);
	}

	/** The release decision: once per generation. `dir` 0 is a cancel. */
	commit(m: CommitMsg) {
		const h = this.#host;
		if (!h || m.seq <= this.#applied) return;
		this.#applied = m.seq;
		if (m.dir === 0 || !this.#origin || m.seq !== this.#seq) return;
		const to = around(h.ids(), this.#origin, m.dir > 0 ? 1 : -1);
		if (to) h.commit(to);
	}

	/** A switch by click or keyboard over a pose still in flight (a swipe settling): let go of it at once, and ignore
	 *  what that gesture still sends. */
	drop() {
		if (this.#active) this.#abort();
	}

	/** No frame for `PAGER_WATCHDOG_MS` while a pose is held: settle on the page the selection is on. */
	#expire(seq: number) {
		if (seq !== this.#seq || !this.#active) return;
		console.warn("[pager] the engine stopped reporting; settling the layers on the selected space");
		void this.#rest(seq);
	}

	#begin(seq: number) {
		const h = this.#host!;
		// A new generation while one still holds its end pose: its transforms are replaced below, so just
		// forget them (Svelte applied the commit when the new origin was selected).
		this.#seq = seq;
		this.#origin = h.active();
		this.#width = h.width();
		for (const id of this.#moved) this.#release(id);
		this.#moved.clear();
	}

	#release(id: string) {
		const el = this.#host?.layer(id);
		el?.style.removeProperty("transform");
		if (el) unmarkRide(el);
		this.#moved.delete(id);
	}

	/** Rest: let Svelte apply the committed selection, drop the transforms, then put natives back. */
	async #rest(seq: number) {
		const h = this.#host;
		if (!h || !this.#active) return;
		this.#active = false;
		clearTimeout(this.#watchdog);
		this.#told = "";
		restRide();
		// The end pose is held while Svelte applies the new roles; once the rest layout is in the DOM it is
		// dropped, so no frame shows an in-between state.
		await h.flush();
		if (seq !== this.#seq || this.#active) return; // a newer generation took over meanwhile
		for (const id of [...this.#moved]) this.#release(id);
		h.moving(false);
	}

	/** Abort without animation (detach, `drop`). */
	#abort() {
		restRide();
		for (const id of [...this.#moved]) this.#release(id);
		if (this.#active) this.#host?.moving(false);
		this.#active = false;
		clearTimeout(this.#watchdog);
		this.#told = "";
		this.#origin = null;
	}
}

export const spacePager = new Pager();
