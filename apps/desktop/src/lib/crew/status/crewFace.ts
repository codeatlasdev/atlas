/** The face of one crewmate as the crew store knows it: the glue between `faceStateOf` and the surfaces that draw it. */
import type { Crewmate } from "#lib/crew.ts";
import type { CrewmateState as FaceState } from "#lib/crew/crewmateFace.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { faceStateOf, toolRunningIn } from "#lib/crew/life.ts";
import { crewLife } from "#lib/crew/life.svelte.ts";
import type { Presence } from "#lib/crew/status/presence.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/**
 * What face `crewmate` wears and the moments its faces play (`ack`, `cheer`), the same for every face of it. Reactive:
 * read it in a `$derived`. `presence` is the crewmate's (`crewPresence`); `sending` is a message on its way.
 */
export function crewFace(
	hostKey: string,
	crewmate: Crewmate,
	presence: Presence,
	opts: { sending?: boolean } = {},
): { state: FaceState; ack: number; cheer: number } {
	const key = crewmateKey(hostKey, crewmate.id);
	return {
		state: faceStateOf({
			offline: presence.kind === "offline",
			state: crewmate.state,
			sending: opts.sending,
			toolRunning: toolRunningIn(crew.runs.get(crewmate.running_task?.id ?? "")),
			sheepish: crewLife.sheepishOf(key),
		}),
		ack: crewLife.ackOf(key),
		cheer: crewLife.cheerOf(key),
	};
}
