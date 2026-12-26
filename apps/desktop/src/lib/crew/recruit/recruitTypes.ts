/** The shapes a recruit conversation (`recruit.svelte.ts`) holds. */
import type { PermissionMode } from "#lib/crew.ts";
import type { RoleKey } from "#lib/crew/crewSetup.ts";
import type { CrewmateLook } from "#lib/crew/look.ts";
import type { CrewmateProjectRef } from "#lib/crew/projectRef.ts";

/** A project of the person's own that the project question offers. */
export interface IdeProject {
	name: string;
	path: string;
	branch?: string;
}

export interface RecruitDraft {
	roleKey: RoleKey | null;
	/** The text the agent reads: English for a role button, the person's own words otherwise. */
	role: string;
	project: CrewmateProjectRef | null;
	name: string;
	agent: string;
	mode: PermissionMode;
	look: CrewmateLook;
}

export interface RecruitMessage {
	kind: "crewmate" | "user";
	text: string;
}

export interface RecruitTiming {
	/** How long the crewmate "types" before each question. */
	typingMs: number;
	/** How long the face says hello after the crewmate is created, before its chat opens. */
	helloMs: number;
	/** How long the crewmate waits for the engine's own words before it says the canned ones. */
	turnMs: number;
}

/** The value of the offer card being edited, and what is typed in it: kept while the panel is away. */
export interface OfferEdit {
	field: "name" | "role" | "project";
	text: string;
}
