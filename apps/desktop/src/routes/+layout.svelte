<script lang="ts">
	/**
	 * The last boundary: whatever no other one holds (the shell's chrome, a route of its own) ends in a card with a
	 * Reload, never in a frozen or half-drawn window.
	 */
	import type { Snippet } from "svelte";
	import Contain from "#lib/errors/Contain.svelte";

	let { children }: { children: Snippet } = $props();
	const reload = () => location.reload();
</script>

<Contain where="Window" variant="fullscreen" close={reload}>
	{@render children()}
</Contain>
