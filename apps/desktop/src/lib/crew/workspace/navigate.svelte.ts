/**
 * Owns: where the main column goes when a person picks a crewmate, a task, its profile, the recruit flow or a server.
 * Every entry point (sidebar row, project page, ⌘K, board, "waiting for you", menus, notifications) goes through these,
 * so "click a crewmate" always shows that crewmate's page whatever view was on screen.
 */
import type { RecruitFlow } from "#lib/crew/recruit/recruit.svelte.ts";
import type { SectionId } from "#lib/crew/settings/dialogSections.ts";
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { serverSection, type ServerSection } from "#lib/crew/settings/serverPage/sections.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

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

class CrewNav {
	/** A panel over the current view, or `null` for the view itself (chat, board, organization). */
	panel = $state<CrewPanel>(null);
	/** The view a panel was opened from, when it was not the crew's: closing the panel goes back to it. */
	#from: typeof ws.view | null = null;
	/** A recruit conversation left half way: the panel takes it up again, until Recruit or a confirmed Cancel. */
	recruiting: RecruitFlow | null = null;

	/** Show `crewmateId`'s chat (and `taskId` in it, when given), whatever view was on screen. */
	async openChat(hostKey: string, crewmateId: string, taskId?: string): Promise<void> {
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
		this.#open({ kind: "profile", hostKey, crewmateId, focus });
	}

	/** Start recruiting a crewmate; nothing is created on the server until the person accepts the offer. */
	openRecruit(seed: Omit<Extract<CrewPanel, { kind: "recruit" }>, "kind"> = {}): void {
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
	}

	/** The row a settings page was asked to reveal has been shown: it is not revealed again. */
	revealed(): void {
		if (this.panel?.kind === "settings") this.panel.item = undefined;
	}

	/** The person closes the panel: back to where it was opened from. */
	closePanel(): void {
		this.panel = null;
		if (this.#from && ws.view === "crew") ws.view = this.#from;
		this.#from = null;
	}

	/** Something else was chosen: the panel goes, what was chosen stays on screen. */
	dropPanel(): void {
		this.panel = null;
		this.#from = null;
	}

	#open(panel: NonNullable<CrewPanel>): void {
		if (ws.view !== "crew") this.#from = ws.view;
		this.panel = panel;
		ws.view = "crew";
	}
}

export const crewNav = new CrewNav();

/**
 * ⌘1…⌘9 with the crew on screen: the n-th crewmate of the sidebar (1-based, `"last"` for ⌘9), shown as its page like
 * every other way into a crewmate, so the chord does something visible on the Board and Organization too.
 */
export function openNthCrewmate(n: number | "last"): void {
	const e = n === "last" ? crew.sidebarOrder.at(-1) : crew.sidebarOrder[n - 1];
	if (e) void crewNav.openChat(e.hostKey, e.crewmateId);
}
