<script lang="ts">
	/** A main place of a workspace: icon, name, and a count when something there asks for a look. */
	import type { Component } from "svelte";
	import "./side.css";

	let {
		icon: Icon,
		label,
		active = false,
		count = 0,
		waiting = false,
		onclick,
	}: {
		icon: Component<{ size?: number }>;
		label: string;
		active?: boolean;
		count?: number;
		/** The count is of things that wait for the person. */
		waiting?: boolean;
		onclick: () => void;
	} = $props();
</script>

<button
	class="side-row place"
	data-side="place"
	data-on={active || undefined}
	aria-current={active ? "page" : undefined}
	{onclick}
>
	<Icon size={14} />
	<span class="label">{label}</span>
	{#if count > 0}<span class="side-count" data-waiting={waiting || undefined}>{count}</span>{/if}
</button>

<style>
	.place {
		display: flex;
		flex: 0 1 auto;
		align-items: center;
		gap: 9px;
		min-width: 0;
		width: 100%;
		height: 30px;
		padding: 0 8px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 13px;
		font-weight: 500;
		color: var(--ca-text-primary);
		text-align: left;
	}
	.label {
		min-width: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
