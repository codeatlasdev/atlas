/** Owns: the name a crew server is said by while it is being updated. */
import { crewServerLabel } from "#lib/crew/sshTarget.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** The label of the server `hostKey` while it is being updated (`""` otherwise), for "Waits for {server} …". */
export function updatingServer(hostKey: string): string {
	const h = crew.servers.find((s) => s.key === hostKey);
	return h && crew.connOf(h) === "updating" ? crewServerLabel(h.name) : "";
}
