<!-- The one field that takes a code: short code, long link, and (where allowed) `user@host`. It says what it recognised
     before anything is pressed; a paste of a whole code goes on by itself, typing never does. -->
<script lang="ts">
	import { CircleAlert, CircleCheck } from "@lucide/svelte";
	import { TextField } from "@codeatlasdev/ui";
	import { recognize, type Where } from "./recognize.ts";

	let {
		value = $bindable(""),
		where,
		label,
		placeholder,
		name = "join-input",
		disabled = false,
		oninput,
		onsubmit,
	}: {
		value?: string;
		where: Where;
		label: string;
		placeholder: string;
		name?: string;
		disabled?: boolean;
		oninput?: (value: string) => void;
		/** Enter, or a paste of a whole code. */
		onsubmit: () => void;
	} = $props();

	const seen = $derived(recognize(value, where));

	/** The field takes the pasted text after this event, so the look at it waits one turn. */
	function pasted(e: ClipboardEvent) {
		const text = e.clipboardData?.getData("text").trim();
		const input = e.currentTarget as HTMLInputElement;
		if (!text) return;
		setTimeout(() => {
			if (input.value.trim() !== text || !recognize(text, where)?.complete) return;
			value = input.value;
			onsubmit();
		});
	}
</script>

<div class="code-field">
	<TextField
		{name}
		{label}
		{placeholder}
		{disabled}
		bind:value
		{oninput}
		autocomplete="off"
		spellcheck={false}
		onpaste={pasted}
		onkeydown={(e: KeyboardEvent) => e.key === "Enter" && onsubmit()}
	/>
	{#if seen}
		<p class="seen" class:warn={seen.warn} role="status" data-testid="code-seen">
			{#if seen.warn}<CircleAlert size={13} aria-hidden="true" />{:else}<CircleCheck
					size={13}
					aria-hidden="true"
				/>{/if}
			<span>{seen.text}</span>
		</p>
	{/if}
</div>

<style>
	.code-field {
		display: flex;
		flex-direction: column;
		gap: 6px;
		min-width: 0;
	}
	.seen {
		display: flex;
		gap: 6px;
		align-items: flex-start;
		margin: 0;
		font-size: 12.5px;
		line-height: 1.45;
		color: var(--ca-text-secondary);
		overflow-wrap: anywhere;
	}
	.seen :global(svg) {
		flex: none;
		margin-top: 2.75px;
		color: var(--ca-semantic-success);
	}
	.seen.warn :global(svg) {
		color: var(--ca-semantic-warning);
	}
</style>
