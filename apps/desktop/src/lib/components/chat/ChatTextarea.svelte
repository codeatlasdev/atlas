<script lang="ts">
	/** The chat's rounded multi-line input (composer box and ask-prompt answers). */
	import type { HTMLTextareaAttributes } from "svelte/elements";

	let { el = $bindable(), ...rest }: { el?: HTMLTextAreaElement | undefined } & HTMLTextareaAttributes =
		$props();
</script>

<textarea class="atlas-field" bind:this={el} {...rest}></textarea>

<style>
	textarea {
		flex: 1;
		resize: none;
		max-height: 200px;
	}
</style>
