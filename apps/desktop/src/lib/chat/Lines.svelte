<!-- The lines of a command, an edit or a search, as an event carried them. -->
<script lang="ts">
	let { lines, wrap = false }: { lines: string[]; wrap?: boolean } = $props();
</script>

<div class="lines ca-selectable" class:wrap>
	{#each lines as line, i (i)}
		<div data-mark={line.startsWith("+ ") ? "add" : line.startsWith("- ") ? "cut" : undefined}>
			{line || " "}
		</div>
	{/each}
</div>

<style>
	.lines {
		min-width: 0;
		padding: 6px 10px;
		border-radius: 8px;
		background: var(--ca-surface-sunken);
		font-family: var(--mono);
		font-size: 12px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
	}
	div > div {
		overflow: hidden;
		white-space: pre;
		text-overflow: ellipsis;
	}
	.wrap > div {
		white-space: pre-wrap;
		overflow-wrap: anywhere;
	}
	[data-mark="add"] {
		color: color-mix(in oklab, var(--ca-semantic-success) 75%, var(--ca-text-primary));
	}
	[data-mark="cut"] {
		color: color-mix(in oklab, var(--ca-semantic-error) 75%, var(--ca-text-primary));
	}
</style>
