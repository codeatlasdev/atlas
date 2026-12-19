import type { SessionMode } from "#lib/crew.ts";
import { m } from "#lib/i18n/m.ts";

/**
 * The choices of the Conversation setting, for a crewmate and for one of its automations: a new conversation for each task,
 * the last one carried on and, on a server that has `crew_session_subject`, one per issue or chat. An automation can also
 * follow its crewmate (`inherit`, value `""`). Call it where it renders: the labels follow the language.
 */
export function sessionOptions({
	inherit = false,
	subject = false,
}: {
	inherit?: boolean;
	subject?: boolean;
}): Array<{ value: SessionMode | ""; label: string }> {
	return [
		...(inherit ? [{ value: "" as const, label: m.crew_profile_session_inherit() }] : []),
		{ value: "fresh", label: m.crew_profile_session_fresh() },
		{ value: "continue", label: m.crew_profile_session_continue() },
		...(subject ? [{ value: "per_subject" as const, label: m.crew_profile_session_per_subject() }] : []),
	];
}
