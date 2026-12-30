/**
 * Owns: where a new crewmate can live now, this computer first. The list is the app's (`crew_places`,
 * feat/crewmate-anywhere); a build without that command has the servers that answer.
 */
import { invoke } from "@tauri-apps/api/core";
import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** `id` is the crew routing key: `""` is this computer. */
export interface Place {
	id: string;
	name: string;
	can_host: boolean;
}

export async function hostingPlaces(): Promise<Place[]> {
	const listed = await invoke<Place[]>("crew_places").catch(() => null);
	if (Array.isArray(listed)) return listed.filter((p) => p.can_host);
	return crew.servers
		.filter((h) => isCrewServerKey(h.key) && crew.connOf(h) === "ok")
		.map((h) => ({ id: h.key, name: h.name, can_host: true }));
}
