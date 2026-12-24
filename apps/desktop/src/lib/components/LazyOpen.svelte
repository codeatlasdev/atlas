<script lang="ts">
	/**
	 * Keeps a dialog-like component out of the startup bundle: its module is fetched the first
	 * time `when` is truthy (the open flag), then it stays mounted, so closing animates as before.
	 * It renders once the module arrives (a few ms for a local chunk), still inside the open flag.
	 */
	import type { Component } from "svelte";
	import Contain from "#lib/errors/Contain.svelte";

	let { when, load }: { when: boolean; load: () => Promise<{ default: Component }> } = $props();

	let View = $state<Component>();
	let requested = false;
	let loaded: Component | undefined;

	$effect(() => {
		if (!when) return;
		// Closed after a crash (below): the module is loaded, so this only mounts it again.
		if (requested && View === undefined && loaded) View = loaded;
		if (requested) return;
		requested = true;
		load().then(
			(m) => (View = loaded = m.default),
			(e) => {
				// A failed chunk fetch must not leave the dialog dead for the session: let the next open retry,
				// and surface the error (window `unhandledrejection` → toast + app log).
				requested = false;
				throw e;
			},
		);
	});
</script>

{#if View}
	<!-- A dialog has no spot of its own: its card floats, and goes when the dialog is closed or opened again. -->
	<Contain where="Dialog" variant="overlay" identity={when} close={() => (View = undefined)}>
		<View />
	</Contain>
{/if}
