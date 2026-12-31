<!-- A settings page that leaves when a button of it closes Settings, as in the dialog. -->
<script lang="ts">
	import type { Component } from "svelte";
	import PageGate from "#lib/settings/PageGate.svelte";
	import { updates } from "#lib/stores/updates.svelte.ts";

	let { page }: { page: Component } = $props();
</script>

{#if updates.open}
	<PageGate {page} />
{/if}
