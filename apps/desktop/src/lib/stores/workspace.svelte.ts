import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { errors } from "#lib/errors/errors.svelte.ts";
import { registerFact } from "#lib/errors/facts.ts";
import { isHostFailure } from "#lib/hostText.ts";
import { m } from "#lib/i18n/m.ts";
import { host, type PtySummary } from "#lib/host.ts";
import { firstMovable, mruNext, pinned, pinnedFirst, pushClosed, snapshot, tabAt } from "#lib/stores/tabs.ts";
import { clampRatio, leaves, removeLeaf, splitAt, splitLeaf } from "#lib/stores/layout.ts";
import { rightNeighbor } from "#lib/stores/preview.ts";
import { ptyRequest } from "#lib/stores/ptySpawn.ts";
import { WorkspacePersist } from "#lib/stores/workspacePersist.svelte.ts";
import { tabTitle } from "#lib/title.ts";
import {
	emptyDoc,
	type Doc,
	type FeedEntry,
	type Layout,
	type Tab,
	type TabGroup,
	type TabKind,
	type Worktree,
} from "#lib/stores/workspaceTypes.ts";

export type { DiffComment, Layout, Tab, Worktree } from "#lib/stores/workspaceTypes.ts";
export { leaves } from "#lib/stores/layout.ts";

const RECENT_TABS = 6;
const FEED_MAX = 500;

export const uid = () => crypto.randomUUID();

class Workspace {
	doc = $state<Doc>(emptyDoc());
	loaded = $state(false);
	/** Live pty ids reported by hostd (session restore). */
	ptys = $state<Record<string, PtySummary>>({});
	/**
	 * The host has listed its terminals since the app started or last reconnected to it. While false, a pty missing
	 * from `ptys` is unknown, not gone: "gone" offers a Restart, which kills the pty it replaces.
	 */
	ptysKnown = $state(false);
	/** Live titles per pty. */
	titles = $state<Record<string, string>>({});
	exited = $state<Record<string, number | null>>({});
	/** Bumped when another client gave a pty a new shell: its view is mounted again. */
	restored = $state<Record<string, number>>({});
	/** Who ended each exited pty (hostd `close::Ended`). */
	endedBy = $state<Record<string, { by: string; signal?: string }>>({});
	hostError = $state<string | null>(null);
	/** The terminal host did not answer the last `syncPtys`: `ptys` is what we knew, not what is true. */
	hostDown = $state(false);
	/** Main area: the selected worktree, a global agents view, or the light editor of a loose file (`loose` store). */
	view = $state<"worktree" | "agents" | "dashboard" | "file">("worktree");
	/** Top-level workspace mode: "ide" is everything today; "crew" is the full-window messenger. */
	appMode = $state<"ide" | "crew">("ide");
	#persist = new WorkspacePersist(this);
	/** Ptys killed by closing their tab that have not reported their exit yet: their last events are ignored. */
	#closing = new Set<string>();

	get selected(): Worktree | undefined {
		return this.doc.worktrees.find((w) => w.id === this.doc.selected);
	}

	worktree(id: string | null | undefined) {
		return this.doc.worktrees.find((w) => w.id === id);
	}

	tab(id: string | null | undefined) {
		return this.doc.tabs.find((t) => t.id === id);
	}

	group(id: string | null | undefined) {
		return this.doc.groups.find((g) => g.id === id);
	}

	tabsOf(worktreeId: string) {
		return this.doc.tabs.filter((t) => t.worktreeId === worktreeId);
	}

	init() {
		return this.#persist.init();
	}

	dispose() {
		this.#persist.dispose();
	}

	/**
	 * What the host reports about a pty (`host://event`). The events of a pty whose tab was closed are dropped: the host
	 * sends its `pty_exit` (and may send a last title) after the kill, which would put back the entry `#forgetPty` removed.
	 */
	ptyEvent(e: {
		ev: string;
		pty?: string;
		title?: string;
		code?: number | null;
		by?: string;
		signal?: string;
	}) {
		const pty = e.pty;
		if (!pty) return;
		if (this.#closing.has(pty)) {
			if (e.ev === "pty_exit") this.#closing.delete(pty);
			return;
		}
		if (e.ev === "pty_title") this.titles[pty] = tabTitle(e.title ?? "");
		if (e.ev === "pty_exit") {
			this.exited[pty] = e.code ?? null;
			if (e.by) this.endedBy[pty] = { by: e.by, signal: e.signal };
		}
		if (e.ev === "pty_returned") {
			delete this.exited[pty];
			delete this.endedBy[pty];
			void this.syncPtys().then(() => (this.restored[pty] = (this.restored[pty] ?? 0) + 1));
		}
	}

	/** A terminal's tab is gone and its pty is being killed: drop what the store knows about it (unless another tab shows it). */
	forgetPty(pty: string, exceptTab?: string) {
		if (this.doc.tabs.some((t) => t.pty === pty && t.id !== exceptTab)) return;
		// An exited pty has no event left to ignore; the note would only wait for one that never comes.
		if (!(pty in this.exited)) this.#closing.add(pty);
		delete this.ptys[pty];
		delete this.titles[pty];
		delete this.exited[pty];
		delete this.endedBy[pty];
	}

	async syncPtys() {
		try {
			const all = await this.#bringBack(await host.ptyList());
			// A killed pty the host still lists must not come back, and one it no longer lists has no event left to wait for.
			const listed = new Set(all.map((p) => p.pty));
			for (const pty of this.#closing) if (!listed.has(pty)) this.#closing.delete(pty);
			const list = all.filter((p) => !this.#closing.has(p.pty));
			// A crewmate's terminal is the crewmate's: not one of the person's (its chat asks hostd for it by itself).
			this.ptys = Object.fromEntries(
				list.filter((p) => !p.scope?.pane_key?.startsWith("crew:")).map((p) => [p.pty, p]),
			);
			for (const p of list) {
				this.titles[p.pty] = tabTitle(p.title);
				if (p.exited) this.exited[p.pty] = p.exited.code;
				if (p.exited?.by) this.endedBy[p.pty] = { by: p.exited.by, signal: p.exited.signal };
				else if (p.returned) delete this.exited[p.pty];
			}
			this.ptysKnown = true;
			this.hostError = null;
			this.hostDown = false;
			errors.hostReachable();
		} catch (e) {
			// Keep `ptys`: an unreachable host says nothing about its terminals, and replacing the map
			// would show every tab as "Terminal is gone" (1.5.0-alpha.5). Report the outage once.
			this.hostError = errText(e);
			this.hostDown = true;
			void errors.captureHost(this.hostError);
		}
	}

	/** Loaded only when the host says a terminal was lost. */
	async #bringBack(list: PtySummary[]): Promise<PtySummary[]> {
		if (!list.some((p) => p.returned && !p.returned.restored)) return list;
		return (await import("#lib/components/terminal/returned.ts")).bringBack(this.doc.tabs, list);
	}

	/** Tab whose pty is gone from hostd, or cold (restored after a hostd restart). Null while unknown (`ptysKnown`). */
	ended(t: Tab): "gone" | "exited" | null {
		if (!t.pty) return null;
		if (!this.ptys[t.pty]) return this.ptysKnown ? "gone" : null;
		if (t.pty in this.exited) return "exited";
		return null;
	}

	// ---------- worktrees ----------

	upsertWorktree(w: Worktree) {
		const i = this.doc.worktrees.findIndex((x) => x.id === w.id);
		if (i < 0) this.doc.worktrees.push(w);
		else this.doc.worktrees[i] = { ...this.doc.worktrees[i], ...w };
	}

	removeWorktree(id: string) {
		// A watched pty is a crewmate's: it keeps running when the worktree goes.
		const ptys = this.tabsOf(id).flatMap((t) => (t.pty && !t.watch ? [t.pty] : []));
		for (const pty of ptys) void host.ptyKill(pty).catch(() => {});
		this.doc.tabs = this.doc.tabs.filter((t) => t.worktreeId !== id);
		for (const pty of ptys) this.forgetPty(pty);
		this.doc.groups = this.doc.groups.filter((g) => g.worktreeId !== id);
		delete this.doc.layouts[id];
		delete this.doc.focusedGroup[id];
		delete this.doc.recentTabs[id];
		delete this.doc.closed[id];
		delete this.doc.diffComments[id];
		delete this.doc.commitDrafts[id];
		this.doc.worktrees = this.doc.worktrees.filter((w) => w.id !== id);
		this.doc.recentWorktrees = this.doc.recentWorktrees.filter((x) => x !== id);
		if (this.doc.selected === id) this.doc.selected = this.doc.worktrees[0]?.id ?? null;
	}

	select(id: string) {
		this.doc.selected = id;
		this.doc.recentWorktrees = [id, ...this.doc.recentWorktrees.filter((x) => x !== id)].slice(0, 20);
		const w = this.worktree(id);
		if (w) {
			w.lastActivityAt = Date.now();
			if (document.hasFocus()) w.unread = false;
		}
		this.ensureLayout(id);
		this.ensurePanel(id);
	}

	// ---------- layout ----------

	ensureLayout(worktreeId: string): Layout {
		let l = this.doc.layouts[worktreeId];
		if (!l || !leaves(l).every((g) => this.group(g))) {
			const g = this.newGroup(worktreeId);
			l = { type: "leaf", group: g.id };
			this.doc.layouts[worktreeId] = l;
			this.doc.focusedGroup[worktreeId] = g.id;
		}
		return l;
	}

	private newGroup(worktreeId: string): TabGroup {
		const g: TabGroup = { id: uid(), worktreeId, activeTab: null, order: [] };
		this.doc.groups.push(g);
		return this.doc.groups[this.doc.groups.length - 1];
	}

	/**
	 * The group with focus, `undefined` for a worktree with no layout yet. A read: it creates nothing, so it is safe
	 * inside `$derived` and templates. To put something in it, use `openGroup`.
	 */
	focusedGroup(worktreeId: string): TabGroup | undefined {
		const l = this.doc.layouts[worktreeId];
		if (!l) return undefined;
		const id = this.doc.focusedGroup[worktreeId];
		if (id && id === this.doc.bottomGroup[worktreeId] && this.group(id)) return this.group(id);
		return this.group(leaves(l).includes(id) ? id : leaves(l)[0]);
	}

	/** The focused group, creating the worktree's layout when it has none: the target of a new tab or split. */
	openGroup(worktreeId: string): TabGroup {
		this.ensureLayout(worktreeId);
		return this.focusedGroup(worktreeId)!;
	}

	/** Active tab of the focused group. */
	focusedTab(worktreeId: string): Tab | undefined {
		return this.tab(this.focusedGroup(worktreeId)?.activeTab);
	}

	focusGroup(groupId: string) {
		const g = this.group(groupId);
		if (g) this.doc.focusedGroup[g.worktreeId] = g.id;
	}

	/** The bottom dock's tab group, created on first use. */
	bottomGroup(worktreeId: string): TabGroup {
		const g = this.group(this.doc.bottomGroup[worktreeId]);
		if (g) return g;
		const ng = this.newGroup(worktreeId);
		this.doc.bottomGroup[worktreeId] = ng.id;
		return ng;
	}

	/** Focus the split tree again (the bottom dock was hidden). */
	focusTree(worktreeId: string) {
		const l = this.ensureLayout(worktreeId);
		if (!leaves(l).includes(this.doc.focusedGroup[worktreeId]))
			this.doc.focusedGroup[worktreeId] = leaves(l)[0];
	}

	/** Split `groupId`; the new group goes right (`h`) or below (`v`). Returns it. */
	split(groupId: string, dir: "h" | "v", moveTab?: string): TabGroup | undefined {
		const g = this.group(groupId);
		if (!g || this.doc.bottomGroup[g.worktreeId] === groupId) return;
		if (moveTab && pinned(this.tab(moveTab))) return;
		const ng = this.newGroup(g.worktreeId);
		this.doc.layouts[g.worktreeId] = splitLeaf(this.doc.layouts[g.worktreeId], groupId, ng.id, dir);
		if (moveTab) this.moveTab(moveTab, ng.id);
		this.focusGroup(ng.id);
		return ng;
	}

	/**
	 * The pane "to the side" of the focused one: the group right of it (never the bottom dock) when the layout has one,
	 * so repeated opens do not keep splitting; else a new group split to its right.
	 */
	sideGroup(worktreeId: string): string | undefined {
		const from = this.openGroup(worktreeId);
		const bottom = this.doc.bottomGroup[worktreeId];
		return (
			rightNeighbor(this.doc.layouts[worktreeId], from.id, (g) => g === bottom) ??
			this.split(from.id, "h")?.id
		);
	}

	setRatio(path: number[], worktreeId: string, ratio: number) {
		const node = splitAt(this.doc.layouts[worktreeId], path);
		if (node) node.ratio = clampRatio(ratio);
	}

	private dropGroupIfEmpty(groupId: string) {
		const g = this.group(groupId);
		if (!g || g.order.length) return;
		// The bottom dock keeps its (possibly empty) group.
		if (this.doc.bottomGroup[g.worktreeId] === groupId) return;
		const l = this.doc.layouts[g.worktreeId];
		if (!l || leaves(l).length <= 1) return;
		this.doc.layouts[g.worktreeId] = removeLeaf(l, groupId)!;
		this.doc.groups = this.doc.groups.filter((x) => x.id !== groupId);
		if (this.doc.focusedGroup[g.worktreeId] === groupId)
			this.doc.focusedGroup[g.worktreeId] = leaves(this.doc.layouts[g.worktreeId])[0];
	}

	// ---------- tabs ----------

	activate(tabId: string) {
		const t = this.tab(tabId);
		const g = this.group(t?.groupId);
		if (!t || !g) return;
		g.activeTab = t.id;
		this.focusGroup(g.id);
		const r = this.doc.recentTabs[t.worktreeId] ?? [];
		this.doc.recentTabs[t.worktreeId] = [t.id, ...r.filter((x) => x !== t.id)].slice(0, RECENT_TABS);
	}

	/**
	 * The Panel is pinned: exactly one per worktree, first tab of the first tree group.
	 * Recreated when missing, pulled back when it ended up elsewhere (old docs, bottom dock).
	 */
	ensurePanel(worktreeId: string) {
		const first = this.group(leaves(this.ensureLayout(worktreeId))[0]);
		if (!first) return;
		const panels = this.tabsOf(worktreeId).filter(pinned);
		// A plain folder has no stack to show: no Panel, and one an older workspace saved for it goes.
		if (this.worktree(worktreeId)?.plain) {
			for (const p of panels) this.closeTab(p.id, true, true);
			return;
		}
		const [keep, ...extra] = panels;
		for (const p of extra) this.closeTab(p.id, true, true);
		if (!keep) {
			this.openTab(worktreeId, { kind: "services", label: "Panel" }, first.id);
			return;
		}
		const from = this.group(keep.groupId);
		if (from && from.id !== first.id) {
			from.order = from.order.filter((x) => x !== keep.id);
			if (from.activeTab === keep.id) from.activeTab = from.order[0] ?? null;
			keep.groupId = first.id;
			first.order.unshift(keep.id);
			this.dropGroupIfEmpty(from.id);
		} else first.order = pinnedFirst(first.order, (id) => this.tab(id));
	}

	openTab(
		worktreeId: string,
		partial: Omit<Tab, "id" | "worktreeId" | "groupId" | "createdAt"> & { id?: string },
		groupId?: string,
	): Tab {
		const g = this.group(groupId) ?? this.openGroup(worktreeId);
		const t: Tab = { ...partial, id: partial.id ?? uid(), worktreeId, groupId: g.id, createdAt: Date.now() };
		this.doc.tabs.push(t);
		const floor = firstMovable(g.order, (id) => this.tab(id));
		const at = pinned(t)
			? 0
			: Math.max(floor, g.activeTab ? g.order.indexOf(g.activeTab) + 1 : g.order.length);
		g.order.splice(at, 0, t.id);
		this.activate(t.id);
		return this.tab(t.id)!;
	}

	/** Focus an existing tab matching `pred`, else open one. */
	reveal(worktreeId: string, pred: (t: Tab) => boolean, partial: Parameters<Workspace["openTab"]>[1]): Tab {
		const existing = this.tabsOf(worktreeId).find(pred);
		if (existing) {
			this.activate(existing.id);
			return existing;
		}
		return this.openTab(worktreeId, partial);
	}

	/** Pinned tabs stay put: they never leave their group and nothing slots in before them. */
	moveTab(tabId: string, toGroup: string, index?: number) {
		const t = this.tab(tabId);
		const from = this.group(t?.groupId);
		const to = this.group(toGroup);
		if (!t || !from || !to || pinned(t)) return;
		from.order = from.order.filter((x) => x !== tabId);
		if (from.activeTab === tabId) from.activeTab = from.order[from.order.length - 1] ?? null;
		to.order = to.order.filter((x) => x !== tabId);
		const floor = firstMovable(to.order, (id) => this.tab(id));
		const at = Math.max(floor, index === undefined ? to.order.length : Math.min(index, to.order.length));
		to.order.splice(at, 0, tabId);
		t.groupId = to.id;
		this.activate(tabId);
		if (from.id !== to.id) this.dropGroupIfEmpty(from.id);
	}

	/** Take a tab (its terminal keeps running) to another worktree and show it there (#1439). */
	moveTabToWorktree(tabId: string, worktreeId: string) {
		const t = this.tab(tabId);
		const to = this.worktree(worktreeId);
		if (!t || !to || t.worktreeId === worktreeId || pinned(t)) return;
		const from = t.worktreeId;
		this.ensureLayout(worktreeId);
		this.ensurePanel(worktreeId);
		const group = this.openGroup(worktreeId);
		this.doc.recentTabs[from] = (this.doc.recentTabs[from] ?? []).filter((id) => id !== tabId);
		t.worktreeId = worktreeId;
		// A restart starts it where it is now.
		t.cwd = to.path;
		t.moveSession = true;
		this.moveTab(tabId, group.id);
		this.select(worktreeId);
		this.activate(tabId);
	}

	/**
	 * Close a tab. The pinned Panel refuses (`false`); `force` is for dropping stray
	 * duplicates. A reopenable tab is remembered for ⌘⇧T.
	 */
	closeTab(tabId: string, killPty = true, force = false): boolean {
		const t = this.tab(tabId);
		if (!t) return false;
		if (pinned(t) && !force) return false;
		if (killPty && t.pty && !t.watch) {
			this.forgetPty(t.pty, tabId);
			void host.ptyKill(t.pty).catch(() => {});
		}
		if (t.kind === "browser") void invoke("browser_close", { tab: t.id }).catch(() => {});
		const g = this.group(t.groupId);
		const i = g ? g.order.indexOf(tabId) : -1;
		// Reopening would start a new terminal with the agent's argv, not watch the task again.
		const snap = t.watch ? null : snapshot(t, i);
		if (snap) this.doc.closed[t.worktreeId] = pushClosed(this.doc.closed[t.worktreeId] ?? [], snap);
		if (g) {
			g.order = g.order.filter((x) => x !== tabId);
			if (g.activeTab === tabId) g.activeTab = g.order[Math.min(i, g.order.length - 1)] ?? null;
		}
		this.doc.tabs = this.doc.tabs.filter((x) => x.id !== tabId);
		const r = this.doc.recentTabs[t.worktreeId];
		if (r) this.doc.recentTabs[t.worktreeId] = r.filter((x) => x !== tabId);
		if (g) this.dropGroupIfEmpty(g.id);
		return true;
	}

	/**
	 * Close a tab the person asked to close: it leaves at once, and hostd ends its program only after {@link HOLD_MS}.
	 * The result brings it back, the same terminal where it was; `false` when the time is up.
	 */
	closeHeld(tabId: string): () => Promise<boolean> {
		const tab = this.tab(tabId);
		const pty = tab?.pty;
		if (!tab || !pty || tab.watch || pty in this.exited || pinned(tab)) {
			this.closeTab(tabId);
			return async () => false;
		}
		const kept = $state.snapshot(tab) as Tab;
		const worktreeId = tab.worktreeId;
		const group = $state.snapshot(this.group(tab.groupId))!;
		const layout = $state.snapshot(this.doc.layouts[worktreeId]);
		const at = group.order.indexOf(tabId);
		const closed = this.doc.closed[worktreeId] ?? [];
		this.closeTab(tabId, false);
		const reopenable = this.doc.closed[worktreeId] !== closed;
		this.forgetPty(pty);
		// A hostd that cannot hold a terminal (an older one) ends it now, as closing always did.
		const held = host.ptyClose(pty, HOLD_MS).then(
			() => true,
			() =>
				host.ptyKill(pty).then(
					() => false,
					() => false,
				),
		);
		return async () => {
			if (this.tab(tabId) || !(await held)) return false;
			try {
				await host.ptyRestore(pty);
			} catch {
				return false;
			}
			this.#closing.delete(pty);
			await this.syncPtys();
			if (!this.worktree(worktreeId)) return false;
			if (!this.group(group.id)) this.#regroup(worktreeId, group, layout);
			const g = this.group(group.id) ?? this.openGroup(worktreeId);
			this.doc.tabs.push({ ...kept, groupId: g.id });
			g.order.splice(Math.max(0, Math.min(at, g.order.length)), 0, tabId);
			if (reopenable) this.doc.closed[worktreeId] = (this.doc.closed[worktreeId] ?? []).slice(0, -1);
			this.activate(tabId);
			return true;
		};
	}

	/** Put back a split that closing its last tab removed, when the others are still as they were. */
	#regroup(worktreeId: string, group: TabGroup, layout: Layout | undefined) {
		const now = this.doc.layouts[worktreeId];
		if (!layout || !now) return;
		const before = leaves(layout).filter((id) => id !== group.id);
		if (before.join() !== leaves(now).join()) return;
		this.doc.layouts[worktreeId] = layout;
		this.doc.groups.push({ ...group, order: [], activeTab: null });
	}

	/** Reopen the most recently closed tab of the worktree. Terminals restart in their cwd. */
	async reopenClosed(worktreeId: string): Promise<Tab | undefined> {
		const stack = this.doc.closed[worktreeId] ?? [];
		const c = stack[stack.length - 1];
		if (!c) return;
		this.doc.closed[worktreeId] = stack.slice(0, -1);
		const groupId = this.openGroup(worktreeId).id;
		let t: Tab | undefined;
		if (c.kind === "terminal") {
			const { argv, env, label, agent, cwd } = c;
			t = await this.newTerminal(worktreeId, { argv, env, label, agent, groupId, cwd });
		} else {
			const { index: _index, ...rest } = c;
			t = this.openTab(worktreeId, { ...rest, kind: rest.kind as TabKind }, groupId);
		}
		const g = this.group(groupId);
		if (t && g && c.index >= 0) {
			const at = Math.max(
				firstMovable(g.order, (id) => this.tab(id)),
				Math.min(c.index, g.order.length - 1),
			);
			g.order = g.order.filter((x) => x !== t.id);
			g.order.splice(at, 0, t.id);
		}
		return t;
	}

	/** ⌘N in the focused group: 1…8 by position, 9 = last. */
	activateNth(worktreeId: string, n: number) {
		const id = tabAt(this.focusedGroup(worktreeId)?.order ?? [], n);
		if (id) this.activate(id);
	}

	/** Tabs of the worktree, most recently used first (⌃Tab order). */
	mru(worktreeId: string): string[] {
		return (this.doc.recentTabs[worktreeId] ?? []).filter((id) => this.tab(id));
	}

	/** Activate the next/previous tab in MRU order relative to `from`. */
	mruStep(worktreeId: string, from: string | null, step: 1 | -1): string | undefined {
		const id = mruNext(this.mru(worktreeId), from, step);
		if (id) this.activate(id);
		return id;
	}

	cycle(worktreeId: string, delta: 1 | -1) {
		const g = this.focusedGroup(worktreeId);
		if (!g?.order.length) return;
		const i = g.activeTab ? g.order.indexOf(g.activeTab) : 0;
		this.activate(g.order[(i + delta + g.order.length) % g.order.length]);
	}

	/** Spawn a pty in the worktree and open it as a terminal tab. */
	async newTerminal(
		worktreeId: string,
		opts: {
			tabId?: string;
			argv?: string[];
			env?: Record<string, string>;
			label?: string;
			agent?: string;
			groupId?: string;
			/** Start in this folder (absolute) instead of the worktree root. */
			cwd?: string;
		} = {},
	): Promise<Tab | undefined> {
		const w = this.worktree(worktreeId);
		if (!w) return;
		const cwd = opts.cwd ?? w.path;
		const tabId = opts.tabId ?? uid();
		try {
			const { pty } = await host.ptyCreate(
				ptyRequest({
					id: tabId,
					worktreeId: w.id,
					cwd,
					argv: opts.argv,
					env: opts.env,
				}),
			);
			this.ptys[pty] = {
				pty,
				cwd,
				argv: opts.argv ?? [],
				scope: {},
				title: "",
				created_at: Date.now() / 1000,
				exited: null,
				pid: null,
			};
			return this.openTab(
				worktreeId,
				{
					id: tabId,
					kind: "terminal",
					label: opts.label ?? "Terminal",
					pty,
					argv: opts.argv ?? [],
					cwd,
					env: opts.env,
					agent: opts.agent,
				},
				opts.groupId,
			);
		} catch (e) {
			this.fail(e);
		}
	}

	/**
	 * Show a terminal that already runs (a crewmate's task) as a tab of the selected worktree (else the first one that is
	 * not archived), or focus the tab that already shows it. Watching never owns the pty: see `Tab.watch`. Returns the
	 * tab, or `undefined` when there is no worktree to hold it.
	 */
	watchPty(p: PtySummary, label: string): Tab | undefined {
		const shown = this.doc.tabs.find((t) => t.pty === p.pty && t.watch);
		const w =
			this.worktree(shown?.worktreeId) ?? this.selected ?? this.doc.worktrees.find((x) => !x.archived);
		if (!w) return;
		this.ptys[p.pty] = p;
		this.titles[p.pty] = tabTitle(p.title);
		if (p.exited) this.exited[p.pty] = p.exited.code;
		this.appMode = "ide";
		this.view = "worktree";
		this.select(w.id);
		if (shown) {
			this.activate(shown.id);
			return shown;
		}
		return this.openTab(w.id, {
			kind: "terminal",
			label,
			pty: p.pty,
			argv: p.argv,
			cwd: p.cwd,
			watch: { host: p.host ?? "local" },
		});
	}

	/** A host failure folds into the one outage toast; anything else is an ordinary error toast. */
	fail(e: unknown) {
		const m = errText(e);
		if (isHostFailure(e, m)) void errors.captureHost(m);
		else toast.error(m);
	}

	/** Recreate the pty of an ended terminal tab with its original argv/cwd. */
	async restart(tabId: string) {
		const t = this.tab(tabId);
		if (!t || t.kind !== "terminal" || t.watch) return;
		// A Restart on a host that is down can only fail the same way: say so once, change nothing.
		if (this.hostDown) {
			void errors.captureHost(this.hostError ?? m.errors_headline_host_title());
			return;
		}
		try {
			const old = t.pty;
			if (old) await host.ptyKill(old).catch(() => {});
			const { pty } = await host.ptyCreate(
				ptyRequest({ ...t, cwd: t.cwd ?? this.worktree(t.worktreeId)?.path ?? "/" }),
			);
			await this.syncPtys();
			t.pty = pty;
			if (old) this.forgetPty(old);
		} catch (e) {
			this.fail(e);
		}
	}

	pushFeed(e: FeedEntry) {
		this.doc.feed = [e, ...this.doc.feed].slice(0, FEED_MAX);
	}
}

/** How long a closed terminal can be brought back: long enough to notice the wrong tab left and reach the notice. */
export const HOLD_MS = 30_000;

export const ws = new Workspace();

// An error report says which workspace was up: the crew messenger, or the IDE's worktree / agents / dashboard / file view.
registerFact("Screen", () => (ws.appMode === "crew" ? "crew" : ws.view));
