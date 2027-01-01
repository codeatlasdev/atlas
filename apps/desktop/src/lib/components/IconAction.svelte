<script lang="ts">
	/** A repeated or secondary action of a row or header: a quiet icon, its name in the tooltip. */
	import { IconButton } from "@codeatlasdev/ui";
	import type { Component } from "svelte";
	import Tip from "#lib/components/Tip.svelte";

	let {
		label,
		name = label,
		icon: Icon,
		onclick,
		disabled = false,
		expanded,
	}: {
		label: string;
		/** Accessible name when it says more than the tooltip (which row the action is on). */
		name?: string;
		icon: Component<{ size?: number }>;
		onclick: () => void;
		disabled?: boolean;
		/** For an action that folds something open under the row. */
		expanded?: boolean;
	} = $props();
</script>

<Tip {label}>
	{#snippet child(props)}
		<IconButton
			{...props}
			size="sm"
			variant="ghost"
			aria-label={name}
			aria-expanded={expanded}
			{disabled}
			{onclick}
		>
			<Icon size={14} />
		</IconButton>
	{/snippet}
</Tip>
