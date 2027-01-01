<!-- A file a message points at: its icon and name; the whole path is the hint. Pressing it opens the file. -->
<script lang="ts">
	import { X } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { fileIcon } from "#lib/icons.ts";

	let {
		path,
		name,
		folder,
		onopen,
		onremove,
	}: {
		path: string;
		name: string;
		/** Said only when another one has the same name. */
		folder?: string | undefined;
		onopen?: ((path: string) => void) | undefined;
		onremove?: (() => void) | undefined;
	} = $props();
</script>

<span class="file" class:removable={!!onremove}>
	<button
		type="button"
		class="open"
		disabled={!onopen}
		title={path}
		aria-label={m.chat_file_open({ name })}
		onclick={() => onopen?.(path)}
	>
		<span class="ico" aria-hidden="true">{@html fileIcon(name)}</span>
		<span class="name">{name}</span>
		{#if folder}<span class="folder">{folder}</span>{/if}
	</button>
	{#if onremove}
		<button
			type="button"
			class="remove"
			aria-label={m.chat_file_remove({ name })}
			title={m.chat_file_remove({ name })}
			onclick={onremove}><X size={12} /></button
		>
	{/if}
</span>

<style>
	.file {
		display: inline-flex;
		align-items: center;
		min-width: 0;
		max-width: 260px;
		height: 30px;
		box-sizing: border-box;
		border: 0.5px solid var(--ca-outline-subtle);
		border-radius: 9px;
		background: var(--ca-surface-raised);
		font-size: 12.5px;
		color: var(--ca-text-primary);
	}
	button {
		padding: 0;
		border: 0;
		background: none;
		font: inherit;
		color: inherit;
		cursor: default;
	}
	.open {
		display: flex;
		align-items: center;
		gap: 7px;
		min-width: 0;
		height: 100%;
		padding: 0 10px 0 8px;
		border-radius: inherit;
	}
	.removable .open {
		padding-right: 4px;
	}
	.open:hover:not(:disabled) .name {
		text-decoration: underline;
		text-underline-offset: 2px;
	}
	.ico {
		flex: none;
		display: grid;
		width: 16px;
		height: 16px;
	}
	.ico :global(svg) {
		width: 16px;
		height: 16px;
	}
	.name,
	.folder {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
	}
	.name {
		min-width: 0;
	}
	.folder {
		flex: 0 2 auto;
		color: var(--ca-text-secondary);
	}
	.remove {
		flex: none;
		display: grid;
		place-items: center;
		width: 24px;
		height: 24px;
		margin-right: 2px;
		border-radius: 7px;
		color: var(--ca-text-secondary);
	}
	.remove:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
</style>
