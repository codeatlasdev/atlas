<script lang="ts">
	/** Above a crewmate's conversation: what it is doing and what comes after, in order. Nothing when it rests. */
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	const running = $derived(crew.tasks.find((t) => t.id === crew.selectedCrewmate?.running_task?.id));
	/** The store holds newest first: the queue runs oldest first. */
	const queued = $derived(crew.tasks.filter((t) => t.state === "queued").toSorted((a, b) => a.ts - b.ts));
	const title = (prompt: string) => prompt.trim().split("\n", 1)[0];
</script>

{#if running || queued.length}
	<dl class="now">
		{#if running}
			<dt>{m.place_now()}</dt>
			<dd>{title(running.prompt)}</dd>
		{/if}
		{#if queued.length}
			<dt>{m.place_in_order()}</dt>
			<dd>
				<ol>
					{#each queued as t (t.id)}<li>{title(t.prompt)}</li>{/each}
				</ol>
			</dd>
		{/if}
	</dl>
{/if}

<style>
	.now {
		display: grid;
		grid-template-columns: max-content minmax(0, 1fr);
		gap: 4px 12px;
		flex: none;
		max-height: 30%;
		overflow-y: auto;
		margin: 0;
		padding: 8px 20px;
		border-bottom: 0.5px solid var(--ca-outline-subtle);
		font-size: 12.5px;
	}
	dt {
		color: var(--ca-text-secondary);
		font-weight: 600;
	}
	dd {
		margin: 0;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	ol {
		margin: 0;
		/* The numbers start in the values' column, where "Now" has its value. */
		padding: 0;
		list-style-position: inside;
	}
	li {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
</style>
