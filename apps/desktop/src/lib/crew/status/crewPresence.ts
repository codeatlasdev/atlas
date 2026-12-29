/** The presence of one crewmate as the crew store knows it: the glue between `presenceOf` and the surfaces. */
import type { Crewmate } from "#lib/crew.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { stepPhrase } from "#lib/crew/stepPhrase.ts";
import { liveOf } from "#lib/crew/status/live.ts";
import { type Presence, presenceOf } from "#lib/crew/status/presence.ts";
import { heldLine } from "#lib/crew/taskState.ts";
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
	// Header, lists and thread say one thing: with no turn running, the task next in line says what holds it, where this
	// build holds it (the open conversation or the board). hostd says `working` already while a start is under way.
	if (presence.kind === "queued" || presence.kind === "working") {
		const open = crew.selected?.hostKey === hostKey && crew.selected.crewmateId === crewmate.id;
		const tasks = open ? crew.tasks : (crew.boardTasks.get(crewmateKey(hostKey, crewmate.id)) ?? []);
		const held = tasks.find((t) => t.state === "queued" && (t.stage || t.waiting_for || t.preparing));
		if (held && !tasks.some((t) => t.state === "running")) {
			return { presence, step: heldLine(held, opts.now ?? clock.now) };
		}
	}
	return {
		presence,
		...(presence.kind === "working" && presence.step ? { step: stepPhrase(presence.step) } : {}),
	};
}
