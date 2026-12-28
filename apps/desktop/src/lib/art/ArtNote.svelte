<!-- A list that is empty and needs no button: the picture over one quiet line, both centred. -->
<script lang="ts">
	import Art from "./Art.svelte";
	import type { SceneName } from "./scenes.ts";

	let { scene, text }: { scene: SceneName; text: string } = $props();
</script>

<div class="art-note">
	<Art {scene} />
	<p>{text}</p>
</div>

<style>
	.art-note {
		padding: 0 10px 8px;
		text-align: center;
		color: var(--ca-text-secondary);
		font-size: 11.5px;
	}
	p {
		margin: 0;
	}
</style>
