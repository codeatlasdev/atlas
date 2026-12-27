<script lang="ts">
	/** Compact find field for terminal and log toolbars: its own input (the bars drive focus and keys), the app's box. */
	import type { HTMLInputAttributes } from "svelte/elements";

	let {
		value = $bindable(""),
		input = $bindable(),
		invalid = false,
		width = 200,
		...rest
	}: {
		value?: string;
		input?: HTMLInputElement | undefined;
		/** Error state (e.g. a regex that does not compile). */
		invalid?: boolean;
		width?: number;
	} & Omit<HTMLInputAttributes, "value" | "width"> = $props();
</script>

<input
	class="atlas-field"
	aria-invalid={invalid || undefined}
	bind:this={input}
	bind:value
	style:width="{width}px"
	{...rest}
/>

<style>
	/* A terminal toolbar is 26px high: the smaller corner. */
	input {
		height: 26px;
		border-radius: var(--ca-radius-sm);
	}
</style>
