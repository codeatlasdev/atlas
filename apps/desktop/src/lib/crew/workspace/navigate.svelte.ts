/**
 * Owns: where the crew workspace goes when a person picks a crewmate, a task, its profile or the recruit flow. Every
 * entry point (sidebar row, first-mate hero, palette, board, Needs you, menus, notifications) goes through these, so
 * "click a crewmate" always shows that crewmate's chat whatever view was on screen.
 */
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** The main panel of the crew workspace besides the view switcher: a crewmate's profile, or the recruit flow. */
export type CrewPanel =
	| { kind: "profile"; hostKey: string; crewmateId: string; focus?: "name" | "role" | "look" }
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

	/** Show a crewmate's profile; `focus` puts the cursor in that field (Rename = "name"). */
	openProfile(hostKey: string, crewmateId: string, focus?: "name" | "role" | "look"): void {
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
