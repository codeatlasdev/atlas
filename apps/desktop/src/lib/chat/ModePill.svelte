<!--
	The permission mode, said in our words: what the engine may do without asking. It weighs what the model button does.
	A mode we do not know keeps the engine's name.
-->
<script lang="ts">
	import { Check, ChevronDown, ShieldCheck } from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";
	import { modeMeaning, modeName } from "./modes.ts";

	let {
		mode,
		engine,
		modes,
		isDefault = false,
		onchange,
	}: {
		/** `undefined`: the engine goes by rules of its own settings, which it does not name as a mode. */
		mode: string | undefined;
		/** The engine's name. */
		engine: string;
		modes: string[];
		/** The engine has not said its mode yet: this is the one it starts in. */
		isDefault?: boolean | undefined;
		onchange: (mode: string) => void;
	} = $props();
	const name = $derived(mode ? modeName(mode) : m.chat_mode_own({ engine }));
</script>

<DropdownMenu align="start">
	{#snippet triggerChild(props)}
		<button
			{...props}
			type="button"
			class="chat-pill"
			title={`${m.project_chat_mode()}: ${(mode && modeMeaning(mode)) || name}${isDefault ? ` (${m.chat_model_default()})` : ""}`}
		>
			<ShieldCheck size={13} aria-hidden="true" />
			<span class="name">{name}</span>
			<span class="chevron" aria-hidden="true"><ChevronDown size={12} /></span>
		</button>
	{/snippet}
	{#each modes as value (value)}
		<DropdownMenuItem onclick={() => onchange(value)}>
			{#snippet icon()}{#if value === mode}<Check />{/if}{/snippet}
			<span class="option chat-mode-option">
				{modeName(value)}
				{#if modeMeaning(value)}<small>{modeMeaning(value)}</small>{/if}
			</span>
		</DropdownMenuItem>
	{/each}
</DropdownMenu>

<style>
	/* The model button beside it draws no box. */
	.chat-pill {
		border: 0;
		color: var(--ca-text-primary);
	}
	/* The kit's row is one line tall; a mode takes a name and what it means, with the check beside the name. */
	:global(.ca-dropdown-item:has(> .chat-mode-option)) {
		align-items: flex-start;
		height: auto;
		min-height: var(--ca-control-height);
		padding-block: 6px;
	}
	:global(.ca-dropdown-item:has(> .chat-mode-option) > .ca-dropdown-item__icon) {
		block-size: 1lh;
	}
	.option {
		display: flex;
		flex-direction: column;
		max-width: 320px;
		white-space: normal;
	}
	.option small {
		font-size: 11.5px;
		color: var(--ca-text-secondary);
	}
	.chevron {
		display: grid;
	}
</style>
