/**
 * Shell state that is not a dock: spaces (one per repo) and back/forward history over
 * (worktree, tab) visits. Space switches by click, keyboard or history are instant.
 */
import { spacePager } from "#lib/shell/pager.ts";
import { colorScheme } from "@codeatlasdev/ui";
import { store } from "#lib/stores/projects.svelte.ts";
import { placeOf } from "#lib/components/sidebar/model.ts";
import type { ProjectView } from "#lib/api.ts";
import { themes } from "#lib/stores/theme.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import {
	neighbour,
	accentOf,
	accentTextOf,
	hueOf,
	stableWindow,
	onAccent,
	spreadHues,
	tintOf,
} from "#lib/shell/space.ts";
import { hueFor } from "#lib/shell/identity.ts";
import { emptyHistory, step, visit, type History, type Visit } from "#lib/shell/history.ts";

class Shell {
	history = $state<History>(emptyHistory());
	/** Entry a back/forward step is landing on; the next recorded visit for it is not new history. */
	#arriving: Visit | null = null;

	/** Every repo in sidebar order. */
	#repos = $derived(store.sorted.filter((p) => !p.parent));
	/**
	 * The spaces: the strip, ⌃1…⌃9, ⌥⌘←/→ and the swipe walk this one list. A repo that is missing or not used lately
	 * (`placeOf`, the sidebar's rule) is left out unless it is the open one. The same array while nothing changes.
	 */
	#shown: ProjectView[] = [];
	spaces = $derived.by(() => {
		const now = Date.now();
		/** Latest activity of each repo, its worktrees included. */
		const last = new Map<string, number>();
		for (const p of store.projects) {
			if (p.parent && p.missing) continue;
			const repo = p.parent ?? p.id;
			last.set(repo, Math.max(last.get(repo) ?? 0, ws.worktree(p.id)?.lastActivityAt ?? now));
		}
		const next = this.#repos.filter(
			(p) => p.id === this.activeId || placeOf(p, last.get(p.id)!, now) === "live",
		);
		if (next.length !== this.#shown.length || next.some((p, i) => p !== this.#shown[i])) this.#shown = next;
		return this.#shown;
	});
	spaceIds = $derived(this.spaces.map((s) => s.id));
	/** Spread derived hues, overridden by the user's color choice (`ProjectView.identity.hue`). */
	hues = $derived.by(() => {
		// Over every repo: a colour never moves because another project fell out of use.
		const spread = spreadHues(this.#repos.map((s) => s.id));
		return Object.fromEntries(this.#repos.map((s) => [s.id, hueFor(s.id, s.identity, spread[s.id])]));
	});

	/** Repo id of the selected worktree (the active space). */
	activeId = $derived.by(() => {
		const cur = store.current;
		return cur ? (cur.parent ?? cur.id) : null;
	});
	active = $derived(this.spaces.find((s) => s.id === this.activeId) ?? null);
	/**
	 * Spaces kept mounted by the pager: the active one, its neighbours, and any layer already mounted within two
	 * places, in sidebar order (`stableWindow`): stepping back and forth mounts and unmounts nothing.
	 */
	#held: string[] = [];
	mounted = $derived.by(() => {
		this.#held = stableWindow(this.spaceIds, this.activeId, this.#held);
		return this.#held;
	});

	get dark() {
		return colorScheme.resolved === "dark";
	}

	accent(spaceId: string) {
		return accentOf(spaceId, this.dark, this.hues[spaceId]);
	}
	/** The glyph/letter colour on a fill of `accent(spaceId)`: black or white, whichever reads (`onAccent`). */
	onAccent(spaceId: string) {
		return onAccent(this.dark, this.hues[spaceId] ?? hueOf(spaceId));
	}
	/** The accent as text: AA on every chrome surface of the live theme (`accentTextOf`). `--space-accent` is for fills. */
	accentText(spaceId: string) {
		const st = themes.current?.style;
		const surfaces = [
			"background",
			"editor.background",
			"surface.background",
			"elevated_surface.background",
		].map((k) => (st?.[k] as string | undefined)?.slice(0, 7) ?? (this.dark ? "#000000" : "#ffffff"));
		return accentTextOf(this.dark, this.hues[spaceId] ?? hueOf(spaceId), surfaces);
	}
	tint(spaceId: string) {
		return tintOf(spaceId, this.dark, this.hues[spaceId]);
	}
	/**
	 * The four `--space-*` custom properties of a space. A layer carries its own, constant for its lifetime, so a
	 * switch changes no inherited property under it: custom properties inherit to every node, and writing them on
	 * the app root restyled ~1700 nodes (9-10 ms) per selection.
	 */
	layerVars(spaceId: string) {
		return {
			accent: this.accent(spaceId),
			text: this.accentText(spaceId),
			onAccent: this.onAccent(spaceId),
			tint: this.tint(spaceId),
		};
	}

	/** Worktree to land on when entering a space: the one last used there, else its main checkout. */
	landing(spaceId: string): string {
		const kids = new Set([spaceId, ...store.projects.filter((p) => p.parent === spaceId).map((p) => p.id)]);
		const last = ws.doc.recentWorktrees.find((id) => kids.has(id) && ws.worktree(id));
		return last ?? spaceId;
	}

	/** Switch to a space, instantly (only a swipe slides: `pager.ts`). */
	switchTo(spaceId: string) {
		if (spaceId === this.activeId) {
			ws.view = "worktree";
			return;
		}
		spacePager.drop();
		this.commitSpace(spaceId);
	}

	/** The state half of a space switch (what the pager calls once it has decided): enter the space. */
	commitSpace(spaceId: string) {
		if (spaceId !== this.activeId || ws.view !== "worktree") this.select(this.landing(spaceId));
	}

	/** Previous / next space, wrapping. */
	cycleSpace(delta: 1 | -1) {
		const to = neighbour(this.spaceIds, this.activeId, delta);
		if (to) this.switchTo(to);
	}

	/** Space `n` (1-based) of the sidebar. */
	spaceAt(n: number) {
		const s = this.spaces[n - 1];
		if (s) this.switchTo(s.id);
	}

	select(worktreeId: string) {
		ws.view = "worktree";
		store.selected = worktreeId;
		ws.select(worktreeId);
	}

	/** Record where the user is now. The arrival of a back/forward step is not a new visit. */
	note(v: Visit) {
		const target = this.#arriving;
		if (target) {
			this.#arriving = null;
			if (target.page || v.page) {
				if (target.page?.id === v.page?.id) return;
			}
			// The tab may run in another copy now: it is still where the step went.
			else if (target.worktreeId === v.worktreeId || (target.tabId && target.tabId === v.tabId)) return;
		}
		this.history = visit(this.history, v);
	}

	#alive = (v: Visit) =>
		v.page ? v.page.alive() : !!ws.worktree(v.worktreeId) && (!v.tabId || !!ws.tab(v.tabId));

	canGo(delta: 1 | -1) {
		return step(this.history, delta, this.#alive) !== null;
	}

	/** Where Back / Forward would land, for the arrow tooltips. */
	target(delta: 1 | -1): Visit | null {
		return step(this.history, delta, this.#alive)?.to ?? null;
	}

	/** ⌘[ / ⌘]: move through the places visited, tabs and views alike, skipping the ones that no longer exist. */
	go(delta: 1 | -1) {
		const r = step(this.history, delta, this.#alive);
		if (!r) return;
		// `history.at` already points at the target, so the visit the layout effect records next is a no-op.
		this.history = r.history;
		if (r.to.page) {
			this.#arriving = r.to;
			r.to.page.go();
			return;
		}
		const tabNow = ws.selected ? (ws.focusedGroup(ws.selected.id)?.activeTab ?? null) : null;
		const unchanged = ws.selected?.id === r.to.worktreeId && (!r.to.tabId || r.to.tabId === tabNow);
		this.#arriving = unchanged ? null : r.to;
		this.select(r.to.worktreeId);
		if (r.to.tabId && ws.tab(r.to.tabId)) ws.activate(r.to.tabId);
	}
}

export const shell = new Shell();
