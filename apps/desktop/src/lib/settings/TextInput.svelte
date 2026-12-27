<script lang="ts">
	import { onDestroy } from "svelte";
	import { TextField } from "@codeatlasdev/ui";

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

<TextField
	class={mono ? "mono-value" : ""}
	size="sm"
	{width}
	aria-label={label}
	{placeholder}
	{value}
	spellcheck="false"
	oninput={(v) => {
		typed = v;
		oninput?.(v);
	}}
	onchange={(v) => {
		typed = null;
		onchange(v);
	}}
/>
