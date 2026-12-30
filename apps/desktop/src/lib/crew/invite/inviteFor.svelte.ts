/**
 * Owns: the project somebody asked to invite a person to, on its way to the People page of its server, which opens the
 * invite on it and forgets it.
 */
import type { CrewRef } from "#lib/place/projectCrew.ts";

export const inviteFor = $state<{ at: CrewRef | null }>({ at: null });
