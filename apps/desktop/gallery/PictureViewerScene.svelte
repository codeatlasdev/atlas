<script lang="ts">
	import { providePictures, type PictureSource } from "#lib/chat/pictureSource.ts";
	import PictureViewer from "#lib/chat/PictureViewer.svelte";
	import type { Shot } from "#lib/chat/pictures.ts";

	let { source, all }: { source: PictureSource; all: Shot[] } = $props();
	// svelte-ignore state_referenced_locally
	providePictures(source);
	let at = $state(0);
	let open = $state(true);
</script>

{#if open}
	<PictureViewer {all} index={at} onindex={(i) => (at = i)} onclose={() => (open = false)} />
{/if}
