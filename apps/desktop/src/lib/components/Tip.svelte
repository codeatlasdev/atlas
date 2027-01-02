<script lang="ts">
	import { Kbd, Tooltip } from "@codeatlasdev/ui";
	import type { Snippet } from "svelte";
	import "#lib/shell/hints.ts";
	import { liveShortcut } from "#lib/keymap.svelte.ts";

	/**
	 * Tooltip for an interactive control; appends the command's current key binding
	 * (it follows user remaps), drawn as a key: "Toggle left dock [⌘B]".
	 */
	let {
		label,
		command,
		hint,
		side = "bottom",
		child,
	}: {
		label: string;
		/** Command id whose binding is shown next to the label. */
		command?: string;
		/** One sentence that explains a word of the label to a person who meets it first here. */
		hint?: string;
		side?: "top" | "bottom" | "left" | "right";
		/** The control; spread `props` onto it. */
		child: Snippet<[Record<string, unknown>]>;
	} = $props();

	let keys = $derived(command ? liveShortcut(command) : undefined);
</script>

{#snippet keyed()}{label}
	<Kbd>{keys}</Kbd>{#if hint}
		· {hint}{/if}{/snippet}
<Tooltip content={keys ? keyed : hint ? `${label} · ${hint}` : label} {side} delay={400}>
	{#snippet triggerChild(props)}
		{@render child(props)}
	{/snippet}
</Tooltip>
