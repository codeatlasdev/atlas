/**
 * Owns: when a page draws what waits for the person. This computer's agents and the crew's questions are drawn together,
 * so the rows do not move under the pointer at the start; a server that does not answer hides nothing for long.
 */
import { onMount } from "svelte";
import { crew } from "#lib/stores/crew.svelte.ts";

const PATIENCE_MS = 2000;

/** Every server that has the list of what waits answered for it once, well or not. */
const attentionRead = () =>
	crew.settled && crew.servers.every((h) => !h.runCap || crew.connOf(h) !== "ok" || h.key in crew.attention);

/** `also`: what else the page waits for before its first draw. */
export function useFirstRead(also: () => boolean = () => true) {
	let overdue = $state(false);
	onMount(() => {
		const timer = setTimeout(() => (overdue = true), PATIENCE_MS);
		return () => clearTimeout(timer);
	});
	return {
		get done() {
			return overdue || (attentionRead() && also());
		},
	};
}
