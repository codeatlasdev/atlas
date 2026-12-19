<!--
  The rows of a crew server that does not answer: the last values this computer read, with every control off (a disabled
  fieldset turns off every native and kit control inside it). The page says why, once, above the section.
-->
<script lang="ts">
	import type { Snippet } from "svelte";

	let { frozen, children }: { frozen: boolean; children: Snippet } = $props();
</script>

<fieldset class="frozen" disabled={frozen}>{@render children()}</fieldset>

<style>
	.frozen {
		display: flex;
		flex-direction: column;
		gap: 22px;
		min-width: 0;
		margin: 0;
		padding: 0;
		border: 0;
	}
</style>
