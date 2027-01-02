/**
 * Owns: where the main column goes when a person picks a crewmate, a task, its profile, the recruit flow or a server.
 * Every entry point (sidebar row, project page, ⌘K, board, "waiting for you", menus, notifications) goes through these,
 * so "click a crewmate" always shows that crewmate's page whatever view was on screen.
 */
import type { RecruitFlow } from "#lib/crew/recruit/recruit.svelte.ts";
import type { SectionId } from "#lib/crew/settings/dialogSections.ts";
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { serverSection, type ServerSection } from "#lib/crew/settings/serverPage/sections.ts";
import { crewServerLabel } from "#lib/crew/sshTarget.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { crewOf } from "#lib/place/origins.svelte.ts";
import { here, type Place } from "#lib/shell/here.svelte.ts";
import type { Page } from "#lib/shell/history.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { m } from "#lib/i18n/m.ts";

/** What a profile opens on: a field that gets the cursor, the look editor, or the project card. */
export type ProfileFocus = "name" | "role" | "look" | "project" | SectionId;

/**
 * What covers the crew view besides the view switcher: a crewmate's profile, the recruit flow, or one crew
 * server's settings (`item` is the row a deep link or a search hit reveals).
 */
export type CrewPanel =
	| { kind: "profile"; hostKey: string; crewmateId: string; focus?: ProfileFocus }
	| { kind: "recruit"; hostKey?: string; project?: { name: string; path: string }; agent?: string }
	| { kind: "settings"; hostKey: string; section: ServerSection; item?: string }
	| null;

/** Whose board and organization are on screen: one server's, one project's, or (`null`) everything. */
export type Scope = { kind: "server"; key: string } | { kind: "project"; id: string } | null;

class CrewNav {
	/** The place the crew's views were opened from: what they show is limited to it until the person widens them. */
	scope = $state.raw<Scope>(null);
	/** A panel over the current view, or `null` for the view itself (chat, board, organization). */
	panel = $state<CrewPanel>(null);
	/** The view a panel was opened from, when it was not the crew's: closing the panel goes back to it. */
	#from: typeof ws.view | null = null;
	#fromScope: Scope = null;
	/** A recruit conversation left half way: the panel takes it up again, until Recruit or a confirmed Cancel. */
	recruiting: RecruitFlow | null = null;

	/** Show `crewmateId`'s chat (and `taskId` in it, when given), whatever view was on screen. */
	async openChat(hostKey: string, crewmateId: string, taskId?: string): Promise<void> {
		this.#keepScope(hostKey);
		this.dropPanel();
		crewView.value = "chat";
		ws.view = "crew";
		if (taskId) crew.focusTask = taskId;
		await crew.select(hostKey, crewmateId);
	}

	/** Show "waiting for you": what stopped for the person, everywhere. */
	openAttention(): void {
		this.dropPanel();
		ws.view = "waiting";
	}

	/** Show a crewmate's profile; `focus` puts the cursor in that field (Rename = "name"), or shows its project. */
	openProfile(hostKey: string, crewmateId: string, focus?: ProfileFocus): void {
		this.#keepScope(hostKey);
		this.#open({ kind: "profile", hostKey, crewmateId, focus });
	}

	/** Start recruiting a crewmate; nothing is created on the server until the person accepts the offer. */
	openRecruit(seed: Omit<Extract<CrewPanel, { kind: "recruit" }>, "kind"> = {}): void {
		if (seed.hostKey !== undefined) this.#keepScope(seed.hostKey);
		this.#open({ kind: "recruit", ...seed });
	}

	/**
	 * Show a crew server's settings page (one server at a time). Without a `hostKey` it is the server of the open
	 * crewmate, else the first crew server that answers, else the first one; with no crew server nothing opens.
	 */
	openSettings(opts: { hostKey?: string; section?: string; item?: string } = {}): void {
		const servers = crew.servers.filter((h) => h.key !== "");
		const selected = crew.selected?.hostKey;
		const hostKey =
			opts.hostKey ??
			servers.find((h) => h.key === selected)?.key ??
			(servers.find((h) => crew.connOf(h) === "ok") ?? servers[0])?.key;
		if (hostKey === undefined) return;
		this.#open({ kind: "settings", hostKey, section: serverSection(opts.section), item: opts.item });
		this.scope = { kind: "server", key: hostKey };
	}

	/** The row a settings page was asked to reveal has been shown: it is not revealed again. */
	revealed(): void {
		if (this.panel?.kind === "settings") this.panel.item = undefined;
	}

	/** The person closes the panel: back to where it was opened from. */
	closePanel(): void {
		this.panel = null;
		this.scope = this.#fromScope;
		if (this.#from && ws.view === "crew") ws.view = this.#from;
		this.#from = null;
	}

	/** Whether the board and organization show this crewmate (or, without one, this server's groups). */
	inScope(hostKey: string, crewmateId?: string): boolean {
		const scope = this.scope;
		if (!scope) return true;
		if (scope.kind === "server") return scope.key === hostKey;
		const p = store.projects.find((x) => x.id === scope.id);
		if (!p) return true;
		const { crewmates, groups } = crewOf(p);
		if (crewmateId === undefined) return groups.some((g) => g.hostKey === hostKey) || hostKey === "";
		return crewmates.some((c) => crewmateKey(c.hostKey, c.id) === crewmateKey(hostKey, crewmateId));
	}

	/** The name of what the board and organization are limited to; empty for everything. */
	scopeName(): string {
		const scope = this.scope;
		if (!scope) return "";
		if (scope.kind === "project") return store.projects.find((p) => p.id === scope.id)?.name ?? "";
		return serverName(scope.key);
	}

	/** Something else was chosen: the panel goes, what was chosen stays on screen. */
	dropPanel(): void {
		this.panel = null;
		this.#from = null;
	}

	/** A server stays the place while what is opened is on it; anything else is its own place. */
	#keepScope(hostKey: string): void {
		const at = here.place;
		if (at.kind !== "server" || at.key !== hostKey) this.scope = null;
	}

	#open(panel: NonNullable<CrewPanel>): void {
		if (!this.panel) this.#fromScope = this.scope;
		if (ws.view !== "crew") this.#from = ws.view;
		this.panel = panel;
		ws.view = "crew";
	}
}

export const crewNav = new CrewNav();

const serverName = (key: string) => crewServerLabel(crew.servers.find((h) => h.key === key)?.name ?? key);
const mateName = (hostKey: string, id: string) =>
	crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === id)?.name ?? "";
const serverThere = (key: string) => crew.servers.some((h) => h.key === key);

/** Whether the open project is one this crewmate takes part in. */
function ofOpenProject(hostKey: string, id: string): boolean {
	const open = store.current;
	const p = open && store.projects.find((x) => x.id === (open.parent ?? open.id));
	return !!p && crewOf(p).crewmates.some((c) => c.hostKey === hostKey && c.id === id);
}

function place(): Place {
	const { panel, scope } = crewNav;
	if (panel?.kind === "settings") return { kind: "server", key: panel.hostKey };
	if (!panel && crewView.value !== "chat") {
		if (scope?.kind === "server") return scope;
		return scope ? { kind: "project" } : { kind: "everywhere" };
	}
	const hostKey = panel ? panel.hostKey : crew.selected?.hostKey;
	const id = panel ? (panel.kind === "profile" ? panel.crewmateId : undefined) : crew.selected?.crewmateId;
	// Opened from a server, what is about that server stays there, whatever projects it takes part in.
	if (hostKey && scope?.kind === "server" && scope.key === hostKey) return { kind: "server", key: hostKey };
	if (panel?.kind === "recruit" && panel.project) return { kind: "project" };
	if (hostKey !== undefined && id && ofOpenProject(hostKey, id)) return { kind: "project" };
	return hostKey ? { kind: "server", key: hostKey } : { kind: "everywhere" };
}

/** The crew's view on screen, as Back finds it again. */
function page(): Page | null {
	const { panel, scope } = crewNav;
	const view = crewView.value;
	if (panel?.kind === "settings") {
		const { hostKey, section } = panel;
		return {
			id: `server:${hostKey}`,
			name: () => serverName(hostKey),
			alive: () => serverThere(hostKey),
			go: () => crewNav.openSettings({ hostKey, section }),
		};
	}
	if (panel?.kind === "recruit") {
		const { hostKey, project, agent } = panel;
		return {
			id: "recruit",
			name: () => m.crew_workspace_sidebar_header_new_crewmate(),
			alive: () => true,
			go: () => crewNav.openRecruit({ hostKey, project, agent }),
		};
	}
	if (panel) {
		const { hostKey, crewmateId } = panel;
		return {
			id: `profile:${crewmateKey(hostKey, crewmateId)}`,
			name: () => mateName(hostKey, crewmateId),
			alive: () => !!mateName(hostKey, crewmateId),
			go: () => crewNav.openProfile(hostKey, crewmateId),
		};
	}
	if (view === "chat") {
		const selected = crew.selected;
		if (!selected) return null;
		const { hostKey, crewmateId } = selected;
		return {
			id: `chat:${crewmateKey(hostKey, crewmateId)}`,
			name: () => mateName(hostKey, crewmateId),
			alive: () => !!mateName(hostKey, crewmateId),
			go: () => {
				void crewNav.openChat(hostKey, crewmateId);
				crewNav.scope = scope;
			},
		};
	}
	const title = () => (view === "board" ? m.crew_workspace_view_bar_board() : m.crew_org_title());
	return {
		id: `${view}:${scope ? (scope.kind === "server" ? scope.key : scope.id) : ""}`,
		name: title,
		alive: () => scope?.kind !== "server" || serverThere(scope.key),
		go: () => {
			crewNav.dropPanel();
			crewNav.scope = scope;
			crewView.value = view;
			ws.view = "crew";
		},
	};
}

here.crew = { place, page };

/**
 * ⌘1…⌘9 with the crew on screen: the n-th crewmate of the sidebar (1-based, `"last"` for ⌘9), shown as its page like
 * every other way into a crewmate, so the chord does something visible on the Board and Organization too.
 */
export function openNthCrewmate(n: number | "last"): void {
	const e = n === "last" ? crew.sidebarOrder.at(-1) : crew.sidebarOrder[n - 1];
	if (e) void crewNav.openChat(e.hostKey, e.crewmateId);
}
