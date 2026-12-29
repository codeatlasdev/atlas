import { flushSync } from "svelte";

/** Runs `read` in an effect (and again whenever what it read changes), for tests of plain modules. Returns the stop. */
export function watch(read: () => void): () => void {
	const stop = $effect.root(() => {
		$effect(read);
	});
	flushSync();
	return stop;
}
