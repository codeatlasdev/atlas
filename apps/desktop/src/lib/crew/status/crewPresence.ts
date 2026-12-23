/** The presence of one crewmate as the crew store knows it: the glue between `presenceOf` and the surfaces. */
import type { Crewmate } from "#lib/crew.ts";
import { stepPhrase } from "#lib/crew/stepPhrase.ts";
import { liveOf } from "#lib/crew/status/live.ts";
import { type Presence, presenceOf } from "#lib/crew/status/presence.ts";
import { clock } from "#lib/clock.svelte.ts";
import { updatingServer } from "#lib/crew/workspace/updating.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/**
 * The presence of `crewmate` on `hostKey` and, while it works, the step it is on in words. Reactive: read it in a
 * `$derived`. `now` defaults to the shared clock (a component that shows it ticks it with `useNow`).
 */
export function crewPresence(
	hostKey: string,
	crewmate: Crewmate,
	opts: { now?: number; starting?: false | "starting" | "slow" } = {},
): { presence: Presence; step?: string } {
	const live = liveOf(crew.runs, crewmate);
	const needs = crew.attention[hostKey]?.entries.filter(
		(e) => e.crewmateId === crewmate.id && e.ready !== 0,
	).length;
	const presence = presenceOf({
		state: crewmate.state,
		status: crew.statusOf(hostKey, crewmate),
		queued: crewmate.queued,
		lastState: crewmate.last?.state,
		serverOk: crew.serverOk(hostKey),
		serverUpdating: !!updatingServer(hostKey),
		needs,
		step: live.step,
		activityAt: live.activityAt,
		starting: opts.starting,
		now: opts.now ?? clock.now,
	});
	return {
		presence,
		...(presence.kind === "working" && presence.step ? { step: stepPhrase(presence.step) } : {}),
	};
}
