<script lang="ts">
	import { onDestroy } from "svelte";
	import FieldInput from "./FieldInput.svelte";

	let {
		value,
		label,
		placeholder,
		mono = false,
		width = "240px",
		onchange,
		oninput,
	}: {
		value: string;
		label: string;
		placeholder?: string;
		mono?: boolean;
		width?: string;
		onchange: (v: string) => void;
		/** Each keystroke, for what must react before the field is left. */
		oninput?: (v: string) => void;
	} = $props();

	// Typed and not yet committed: Escape closing the dialog removes the field with no `change` event.
	let typed: string | null = null;
	onDestroy(() => typed !== null && onchange(typed));
</script>

<FieldInput
	class={mono ? "text mono" : "text"}
	style="width: {width}"
	aria-label={label}
	{placeholder}
	{value}
	spellcheck="false"
	oninput={(e) => {
		typed = e.currentTarget.value;
		oninput?.(typed);
	}}
	onchange={(e) => {
		typed = null;
		onchange(e.currentTarget.value);
	}}
/>
