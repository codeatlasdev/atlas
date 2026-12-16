/**
 * Owns: where the crew workspace goes when a person picks a crewmate, a task, its profile or the recruit flow. Every
 * entry point (sidebar row, first-mate hero, palette, board, Needs you, menus, notifications) goes through these, so
 * "click a crewmate" always shows that crewmate's chat whatever view was on screen.
 */
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** What a profile opens on: a field that gets the cursor, the look editor, or the project card. */
export type ProfileFocus = "name" | "role" | "look" | "project";

/** The main panel of the crew workspace besides the view switcher: a crewmate's profile, or the recruit flow. */
export type CrewPanel =
	| { kind: "profile"; hostKey: string; crewmateId: string; focus?: ProfileFocus }
	| { kind: "recruit"; hostKey?: string; project?: { name: string; path: string }; agent?: string }
	| null;

class CrewNav {
	/** A panel over the current view, or `null` for the view itself (chat, board, Needs you, organization). */
	panel = $state<CrewPanel>(null);

	/** Show `crewmateId`'s chat (and `taskId` in it, when given), whatever view was on screen. */
	async openChat(hostKey: string, crewmateId: string, taskId?: string): Promise<void> {
		this.panel = null;
		crewView.value = "chat";
		if (taskId) crew.focusTask = taskId;
		await crew.select(hostKey, crewmateId);
	}

	/** Show Needs you: what waits for a person, across every crewmate. */
	openAttention(): void {
		this.panel = null;
		crewView.value = "attention";
	}

	/** Show a crewmate's profile; `focus` puts the cursor in that field (Rename = "name"), or shows its project. */
	openProfile(hostKey: string, crewmateId: string, focus?: ProfileFocus): void {
		this.panel = { kind: "profile", hostKey, crewmateId, focus };
	}

	/** Start recruiting a crewmate; nothing is created on the server until the person accepts the offer. */
	openRecruit(seed: Omit<Extract<CrewPanel, { kind: "recruit" }>, "kind"> = {}): void {
		this.panel = { kind: "recruit", ...seed };
	}

	closePanel(): void {
		this.panel = null;
	}
}

export const crewNav = new CrewNav();

/**
 * ⌘1…⌘9 in the Crew workspace: the n-th crewmate of the sidebar (1-based, `"last"` for ⌘9), shown as its chat like every
 * other way into a crewmate, so the chord does something visible on the Board, Needs you and Organization too.
 */
export function openNthCrewmate(n: number | "last"): void {
	const e = n === "last" ? crew.sidebarOrder.at(-1) : crew.sidebarOrder[n - 1];
	if (e) void crewNav.openChat(e.hostKey, e.crewmateId);
}
