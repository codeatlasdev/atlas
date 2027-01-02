import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { errors } from "#lib/errors/errors.svelte.ts";
import { registerFact } from "#lib/errors/facts.ts";
import { isHostFailure } from "#lib/hostText.ts";
import { m } from "#lib/i18n/m.ts";
import { host, type PtySummary } from "#lib/host.ts";
import {
	firstMovable,
	mruNext,
	pinned,
	pinnedFirst,
	pushClosed,
	snapshot,
	tabAt,
	type ClosedTab,
} from "#lib/stores/tabs.ts";
import { clampRatio, leaves, splitAt, splitLeaf } from "#lib/stores/layout.ts";
import { rightNeighbor } from "#lib/stores/preview.ts";
import { dropIfEmpty, homeOf, rehome, sweepWindow, unplace, windowTabs } from "#lib/stores/windows.ts";
import { docks } from "#lib/stores/docks.svelte.ts";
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
	type Page,
} from "#lib/stores/workspaceTypes.ts";

export type { DiffComment, Layout, Tab, Worktree } from "#lib/stores/workspaceTypes.ts";
export { leaves } from "#lib/stores/layout.ts";

const RECENT_TABS = 20;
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
	/**
	 * What the main column shows: the workbench, the Agents page, the open project's page, "waiting for you",
	 * computers and servers, a crewmate or a crew view, or a loose file.
	 */
	view = $state<"worktree" | "channel" | "crew" | "file" | Page>("worktree");
	#persist = new WorkspacePersist(this);
	/** Ptys killed by closing their tab that have not reported their exit yet: their last events are ignored. */
	#closing = new Set<string>();
	/** Told when the focus moved to a tab of another copy of the project, which is now the one looked at. */
	onLook: ((worktreeId: string) => void) | undefined;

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

	/** The window of tabs of the project a worktree belongs to (`windows.ts`). */
	home(worktreeId: string): string {
		return homeOf(this.doc, worktreeId);
	}

	/** The tabs that run in this copy. */
	tabsOf(worktreeId: string) {
		return this.doc.tabs.filter((t) => t.worktreeId === worktreeId);
	}

	/** Every tab of the project's window, whichever copy it runs in. */
	tabsIn(worktreeId: string) {
		return windowTabs(this.doc, this.home(worktreeId));
	}

	/** In front in one of the panes of the project looked at: two copies of it can be side by side. */
	inFront(t: Tab): boolean {
		const selected = this.doc.selected;
		if (!selected || this.home(selected) !== this.home(t.worktreeId)) return false;
		return this.group(t.groupId)?.activeTab === t.id;
	}

	/** In front, and no page over it. */
	onScreen(t: Tab): boolean {
		return this.view === "worktree" && this.inFront(t);
	}

	/** Another copy of the project looked at: what opens there by itself waits behind the tab in front. */
	behind(worktreeId: string): boolean {
		const selected = this.doc.selected;
		return !!selected && selected !== worktreeId && this.home(selected) === this.home(worktreeId);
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
		const from = this.home(w.id);
		if (i < 0) this.doc.worktrees.push(w);
		else this.doc.worktrees[i] = { ...this.doc.worktrees[i], ...w };
		if (this.home(w.id) === from) return;
		rehome(this.doc, w.id, from);
		if (this.doc.selected === w.id) this.select(w.id);
	}

	removeWorktree(id: string) {
		// A watched pty is a crewmate's: it keeps running when the worktree goes.
		const gone = this.tabsOf(id);
		for (const t of this.doc.detached) if (t.worktreeId === id) this.endDetached(t.id);
		const home = this.home(id);
		const ptys = gone.flatMap((t) => (t.pty && !t.watch ? [t.pty] : []));
		for (const pty of ptys) void host.ptyKill(pty).catch(() => {});
		this.doc.tabs = this.doc.tabs.filter((t) => t.worktreeId !== id);
		for (const pty of ptys) this.forgetPty(pty);
		unplace(this.doc, home, new Set(gone.map((t) => t.id)));
		const closed = this.doc.closed[home];
		if (closed) this.doc.closed[home] = closed.filter((c) => (c.worktreeId ?? home) !== id);
		delete this.doc.diffComments[id];
		delete this.doc.commitDrafts[id];
		this.doc.worktrees = this.doc.worktrees.filter((w) => w.id !== id);
		this.doc.recentWorktrees = this.doc.recentWorktrees.filter((x) => x !== id);
		sweepWindow(this.doc, home);
		if (this.doc.selected === id)
			this.doc.selected =
				(this.doc.worktrees.find((w) => w.id === home) ?? this.doc.worktrees[0])?.id ?? null;
		this.#follow(this.focusedTab(home));
	}

	/** Look at a copy of a project: its files, git and services, with the tab last used in it in front. */
	select(id: string) {
		this.#look(id);
		this.ensureLayout(id);
		this.ensurePanel(id);
		const now = this.focusedTab(id);
		if (now && (pinned(now) || now.worktreeId === id)) return;
		const own = this.tabsOf(id).filter((t) => !pinned(t));
		const last = this.mru(id).find((tab) => own.some((t) => t.id === tab)) ?? own.at(-1)?.id;
		if (last) return this.activate(last);
		this.#rest(id);
	}

	/** How many times a new chat was asked for: the screen that asks takes the next key each time. */
	asked = $state(0);

	/** A new chat: the screen that asks what to work on, in `groupId` or where the person is. A tab comes with the send. */
	ask(id: string, groupId?: string) {
		this.view = "worktree";
		this.#look(id);
		this.ensureLayout(id);
		this.ensurePanel(id);
		this.#rest(id, groupId);
		this.asked++;
	}

	/** No tab in front, which is the screen that asks. The bottom dock keeps its terminal: the box is for the panes. */
	#rest(id: string, groupId?: string) {
		const home = this.home(id);
		const at = (groupId && this.group(groupId)) || this.focusedGroup(id);
		const g = at?.id === this.doc.bottomGroup[home] ? this.group(leaves(this.doc.layouts[home]!)[0]) : at;
		if (!g) return;
		g.activeTab = null;
		this.doc.focusedGroup[home] = g.id;
	}

	#look(id: string) {
		this.doc.selected = id;
		this.doc.recentWorktrees = [id, ...this.doc.recentWorktrees.filter((x) => x !== id)].slice(0, 20);
		const w = this.worktree(id);
		if (!w) return;
		w.lastActivityAt = Date.now();
		if (document.hasFocus()) w.unread = false;
	}

	/** The copy looked at is the one the focused tab runs in. The Panel belongs to all of them and moves nothing. */
	#follow(t: Tab | undefined) {
		const selected = this.doc.selected;
		if (!t || !selected || pinned(t) || t.worktreeId === selected) return;
		if (this.home(selected) !== this.home(t.worktreeId)) return;
		this.#look(t.worktreeId);
		this.onLook?.(t.worktreeId);
	}

	// ---------- layout ----------

	ensureLayout(worktreeId: string): Layout {
		const home = this.home(worktreeId);
		let l = this.doc.layouts[home];
		if (!l || !leaves(l).every((g) => this.group(g))) {
			const g = this.newGroup(home);
			l = { type: "leaf", group: g.id };
			this.doc.layouts[home] = l;
			this.doc.focusedGroup[home] = g.id;
		}
		return l;
	}

	private newGroup(home: string): TabGroup {
		const g: TabGroup = { id: uid(), worktreeId: home, activeTab: null, order: [] };
		this.doc.groups.push(g);
		return this.doc.groups[this.doc.groups.length - 1];
	}

	/**
	 * The group with focus, `undefined` for a project with no layout yet. A read: it creates nothing, so it is safe
	 * inside `$derived` and templates. To put something in it, use `openGroup`. A hidden bottom dock never has the focus:
	 * what has it is on screen, also in a document saved with the focus left behind there.
	 */
	focusedGroup(worktreeId: string): TabGroup | undefined {
		const home = this.home(worktreeId);
		const l = this.doc.layouts[home];
		if (!l) return undefined;
		const id = this.doc.focusedGroup[home];
		if (id && id === this.doc.bottomGroup[home] && docks.bottom && this.group(id)) return this.group(id);
		return this.group(leaves(l).includes(id) ? id : leaves(l)[0]);
	}

	/** The focused group, creating the project's layout when it has none: the target of a new tab or split. */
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
		if (!g) return;
		this.doc.focusedGroup[g.worktreeId] = g.id;
		this.#follow(this.tab(g.activeTab));
	}

	/** The bottom dock's tab group, created on first use. */
	bottomGroup(worktreeId: string): TabGroup {
		const home = this.home(worktreeId);
		const g = this.group(this.doc.bottomGroup[home]);
		if (g) return g;
		const ng = this.newGroup(home);
		this.doc.bottomGroup[home] = ng.id;
		return ng;
	}

	/** Focus the split tree again (the bottom dock was hidden). */
	focusTree(worktreeId: string) {
		const l = this.ensureLayout(worktreeId);
		if (!leaves(l).includes(this.doc.focusedGroup[this.home(worktreeId)])) this.focusGroup(leaves(l)[0]);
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
		const home = this.home(worktreeId);
		const bottom = this.doc.bottomGroup[home];
		return (
			rightNeighbor(this.doc.layouts[home], from.id, (g) => g === bottom) ?? this.split(from.id, "h")?.id
		);
	}

	setRatio(path: number[], worktreeId: string, ratio: number) {
		const node = splitAt(this.doc.layouts[this.home(worktreeId)], path);
		if (node) node.ratio = clampRatio(ratio);
	}

	// ---------- tabs ----------

	activate(tabId: string) {
		const t = this.tab(tabId);
		const g = this.group(t?.groupId);
		if (!t || !g) return;
		// Chosen from a list, a switcher or a history: a tab of the bottom dock is shown with the dock.
		if (this.doc.bottomGroup[g.worktreeId] === g.id) {
			docks.bottom = true;
			docks.zoomed = false;
		}
		g.activeTab = t.id;
		this.focusGroup(g.id);
		const w = this.worktree(t.worktreeId);
		if (w?.unread && document.hasFocus()) w.unread = false;
		const r = this.doc.recentTabs[g.worktreeId] ?? [];
		this.doc.recentTabs[g.worktreeId] = [t.id, ...r.filter((x) => x !== t.id)].slice(0, RECENT_TABS);
	}

	/**
	 * The Panel is pinned: exactly one per project, first tab of the first tree group.
	 * Recreated when missing, pulled back when it ended up elsewhere (old docs, bottom dock).
	 */
	ensurePanel(worktreeId: string) {
		const first = this.group(leaves(this.ensureLayout(worktreeId))[0]);
		if (!first) return;
		const home = this.home(worktreeId);
		const panels = this.tabsIn(worktreeId).filter(pinned);
		// A plain folder has no stack to show: no Panel, and one an older workspace saved for it goes.
		if (this.worktree(home)?.plain) {
			for (const p of panels) this.closeTab(p.id, true, true);
			return;
		}
		// An older app had one per copy: the one in front stays.
		const keep = panels.find((p) => this.group(p.groupId)?.activeTab === p.id) ?? panels[0];
		for (const p of panels) if (p !== keep) this.closeTab(p.id, true, true);
		if (!keep) {
			// Behind: a project opens on its message box, and the Panel is one press away.
			this.openTab(home, { kind: "services", label: "Panel" }, first.id, false);
			return;
		}
		keep.worktreeId = home;
		const from = this.group(keep.groupId);
		if (from && from.id !== first.id) {
			from.order = from.order.filter((x) => x !== keep.id);
			if (from.activeTab === keep.id) from.activeTab = from.order[0] ?? null;
			keep.groupId = first.id;
			first.order.unshift(keep.id);
			dropIfEmpty(this.doc, from.id);
		} else first.order = pinnedFirst(first.order, (id) => this.tab(id));
	}

	openTab(
		worktreeId: string,
		partial: Omit<Tab, "id" | "worktreeId" | "groupId" | "createdAt"> & { id?: string },
		groupId?: string,
		/** False: it waits behind the tab in front. */
		front = true,
	): Tab {
		const g = this.group(groupId) ?? this.openGroup(worktreeId);
		const t: Tab = { ...partial, id: partial.id ?? uid(), worktreeId, groupId: g.id, createdAt: Date.now() };
		this.doc.tabs.push(t);
		const floor = firstMovable(g.order, (id) => this.tab(id));
		const at = pinned(t)
			? 0
			: Math.max(floor, g.activeTab ? g.order.indexOf(g.activeTab) + 1 : g.order.length);
		g.order.splice(at, 0, t.id);
		if (front || !(g.activeTab || pinned(t))) this.activate(t.id);
		return this.tab(t.id)!;
	}

	/** Focus the copy's tab matching `pred` (the Panel is every copy's), else open one. */
	reveal(worktreeId: string, pred: (t: Tab) => boolean, partial: Parameters<Workspace["openTab"]>[1]): Tab {
		const existing = (pinned(partial) ? this.tabsIn(worktreeId) : this.tabsOf(worktreeId)).find(pred);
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
		if (from.id !== to.id) dropIfEmpty(this.doc, from.id);
	}

	/** A tab (its terminal keeps running) is of another worktree from now on: shown there, restarted there (#1439). */
	moveTabToWorktree(tabId: string, worktreeId: string) {
		const t = this.tab(tabId);
		const to = this.worktree(worktreeId);
		if (!t || !to || t.worktreeId === worktreeId || pinned(t)) return;
		const from = this.home(t.worktreeId);
		t.worktreeId = worktreeId;
		t.cwd = to.path;
		t.moveSession = true;
		if (this.home(worktreeId) !== from) {
			this.ensureLayout(worktreeId);
			this.ensurePanel(worktreeId);
			this.doc.recentTabs[from] = (this.doc.recentTabs[from] ?? []).filter((id) => id !== tabId);
			this.moveTab(tabId, this.openGroup(worktreeId).id);
		}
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
		const home = this.home(t.worktreeId);
		const i = g ? g.order.indexOf(tabId) : -1;
		// Reopening would start a new terminal with the agent's argv, not watch the task again.
		const snap = t.watch ? null : snapshot(t, i);
		if (snap) this.doc.closed[home] = pushClosed(this.doc.closed[home] ?? [], snap);
		if (g) {
			g.order = g.order.filter((x) => x !== tabId);
			if (g.activeTab === tabId) {
				const next = g.order[Math.min(i, g.order.length - 1)];
				// The last one closed gives way to the message box, not to the services.
				g.activeTab = next && (pinned(t) || !pinned(this.tab(next))) ? next : null;
			}
		}
		this.doc.tabs = this.doc.tabs.filter((x) => x.id !== tabId);
		const r = this.doc.recentTabs[home];
		if (r) this.doc.recentTabs[home] = r.filter((x) => x !== tabId);
		if (g) dropIfEmpty(this.doc, g.id);
		// The Panel is every copy's: one closed because there were two moves nobody.
		if (!pinned(t)) this.#follow(this.focusedTab(home));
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
		const home = this.home(worktreeId);
		const group = $state.snapshot(this.group(tab.groupId))!;
		const layout = $state.snapshot(this.doc.layouts[home]);
		const at = group.order.indexOf(tabId);
		const closed = this.doc.closed[home] ?? [];
		this.closeTab(tabId, false);
		const reopenable = this.doc.closed[home] !== closed;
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
			if (!this.group(group.id)) this.#regroup(home, group, layout);
			const g = this.group(group.id) ?? this.openGroup(worktreeId);
			this.doc.tabs.push({ ...kept, groupId: g.id });
			g.order.splice(Math.max(0, Math.min(at, g.order.length)), 0, tabId);
			if (reopenable) this.doc.closed[home] = (this.doc.closed[home] ?? []).slice(0, -1);
			this.activate(tabId);
			return true;
		};
	}

	/**
	 * Close a terminal's tab and leave its program running: the sidebar keeps its row, and opens the same one again.
	 * `false`: there is no program of its own to keep.
	 */
	detach(tabId: string): boolean {
		const t = this.tab(tabId);
		if (!t?.pty || t.watch || pinned(t) || t.pty in this.exited) return false;
		const kept = $state.snapshot(t) as Tab;
		const home = this.home(t.worktreeId);
		const closed = this.doc.closed[home];
		this.closeTab(tabId, false);
		// Not something to reopen with ⌘⇧T: that would start a second program.
		if (closed) this.doc.closed[home] = closed;
		else delete this.doc.closed[home];
		this.doc.detached.push(kept);
		return true;
	}

	/** Open a kept terminal again, as it was. */
	reattach(tabId: string): Tab | undefined {
		const i = this.doc.detached.findIndex((t) => t.id === tabId);
		const kept = this.doc.detached[i];
		if (!kept || !this.worktree(kept.worktreeId)) return;
		this.doc.detached.splice(i, 1);
		const g = this.openGroup(kept.worktreeId);
		this.doc.tabs.push({ ...kept, groupId: g.id });
		g.order.push(tabId);
		this.activate(tabId);
		return this.tab(tabId);
	}

	/** End a kept terminal's program and forget its row. */
	endDetached(tabId: string) {
		const kept = this.doc.detached.find((t) => t.id === tabId);
		if (!kept) return;
		this.doc.detached = this.doc.detached.filter((t) => t.id !== tabId);
		if (!kept.pty) return;
		this.forgetPty(kept.pty);
		void host.ptyKill(kept.pty).catch(() => {});
	}

	/** Put back a split that closing its last tab removed, when the others are still as they were. */
	#regroup(home: string, group: TabGroup, layout: Layout | undefined) {
		const now = this.doc.layouts[home];
		if (!layout || !now) return;
		const before = leaves(layout).filter((id) => id !== group.id);
		if (before.join() !== leaves(now).join()) return;
		this.doc.layouts[home] = layout;
		this.doc.groups.push({ ...group, order: [], activeTab: null });
	}

	/** What {@link reopenClosed} would bring back, newest last. */
	closedIn(worktreeId: string): ClosedTab[] {
		return this.doc.closed[this.home(worktreeId)] ?? [];
	}

	/** Reopen the most recently closed tab of the project, in the copy it ran in. Terminals restart in their cwd. */
	async reopenClosed(worktreeId: string): Promise<Tab | undefined> {
		const stack = this.closedIn(worktreeId);
		const c = stack[stack.length - 1];
		if (!c) return;
		const home = this.home(worktreeId);
		this.doc.closed[home] = stack.slice(0, -1);
		const at = this.worktree(c.worktreeId) ? c.worktreeId! : home;
		const groupId = this.openGroup(worktreeId).id;
		let t: Tab | undefined;
		if (c.kind === "terminal") {
			const { argv, env, label, agent, cwd } = c;
			t = await this.newTerminal(at, { argv, env, label, agent, groupId, cwd });
		} else {
			const { index: _index, worktreeId: _at, ...rest } = c;
			t = this.openTab(at, { ...rest, kind: rest.kind as TabKind }, groupId);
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

	/** Tabs of the project, most recently used first (⌃Tab order). */
	mru(worktreeId: string): string[] {
		return (this.doc.recentTabs[this.home(worktreeId)] ?? []).filter((id) => this.tab(id));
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
			/** False: its tab waits behind the one in front. */
			front?: boolean;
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
				opts.front,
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

// An error report says what was on screen.
registerFact("Screen", () => ws.view);
