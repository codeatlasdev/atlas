<script lang="ts">
	import Contain from "#lib/errors/Contain.svelte";
	import CrashProbe from "#lib/errors/CrashProbe.svelte";

	let { titlebar = false, close }: { titlebar?: boolean; close?: () => void } = $props();
	let identity = $state("one");
	export function show(next: string) {
		identity = next;
	}
</script>

<Contain where="Source control" file="status" {identity} {titlebar} {close} hint="The rest still works.">
	<CrashProbe id="probe" />
	<p>content</p>
</Contain>
