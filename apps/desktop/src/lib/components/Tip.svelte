<script lang="ts">
	import { Tooltip } from "@codeatlasdev/ui";
	import type { Snippet } from "svelte";
	import { liveShortcut } from "#lib/keymap.svelte.ts";

	/**
	 * Tooltip for an interactive control; appends the command's current key binding
	 * (it follows user remaps), e.g. "Toggle left dock  ⌘B".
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
	let name = $derived(keys ? `${label}  ${keys}` : label);
</script>

<Tooltip content={hint ? `${name} · ${hint}` : name} {side} delay={400}>
	{#snippet triggerChild(props)}
		{@render child(props)}
	{/snippet}
</Tooltip>
