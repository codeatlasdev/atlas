<!--
	The permission mode, said in our words: what the engine may do without asking. It weighs what the model button does.
	A mode we do not know keeps the engine's name.
-->
<script lang="ts">
	import { Check, ChevronDown, ShieldCheck } from "@lucide/svelte";
	import { DropdownMenu, DropdownMenuItem } from "@codeatlasdev/ui";
	import { m } from "#lib/i18n/m.ts";

	let { mode, modes, onchange }: { mode: string; modes: string[]; onchange: (mode: string) => void } =
		$props();

	const nameOf = (value: string) =>
		value === "default" || value === "manual"
			? m.chat_mode_ask()
			: value === "acceptEdits"
				? m.chat_mode_edits()
				: value === "plan"
					? m.chat_mode_plan()
					: value === "auto"
						? m.chat_mode_auto()
						: value === "dontAsk"
							? m.chat_mode_deny()
							: value === "bypassPermissions"
								? m.chat_mode_never()
								: value;
</script>

<DropdownMenu align="start">
	{#snippet triggerChild(props)}
		<button {...props} type="button" class="chat-pill" title={`${m.project_chat_mode()}: ${nameOf(mode)}`}>
			<ShieldCheck size={13} aria-hidden="true" />
			<span class="name">{nameOf(mode)}</span>
			<span class="chevron" aria-hidden="true"><ChevronDown size={12} /></span>
		</button>
	{/snippet}
	{#each modes as value (value)}
		<DropdownMenuItem onclick={() => onchange(value)}>
			{#snippet icon()}{#if value === mode}<Check />{/if}{/snippet}
			{nameOf(value)}
		</DropdownMenuItem>
	{/each}
</DropdownMenu>

<style>
	/* The model button beside it draws no box. */
	.chat-pill {
		border: 0;
		color: var(--ca-text-primary);
	}
	.chevron {
		display: grid;
	}
</style>
