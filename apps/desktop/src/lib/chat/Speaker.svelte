<!-- Who says what is under it (an agent, a crewmate, a person, you), with their face where they have one. -->
<script lang="ts">
	import type { Snippet } from "svelte";

	let {
		name,
		face,
		note,
		end = false,
		id,
	}: {
		name: string;
		face?: Snippet | undefined;
		/** Said after the name: where an answer was given from. */
		note?: string | undefined;
		/** On the person's side of the thread. */
		end?: boolean;
		id?: string | undefined;
	} = $props();
</script>

<div class="speaker" class:end data-author={id}>
	{@render face?.()}
	<span class="name">{name}</span>
	{#if note}<span class="note">· {note}</span>{/if}
</div>

<style>
	.speaker {
		display: flex;
		align-items: center;
		align-self: flex-start;
		gap: 8px;
		max-width: 100%;
		min-width: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.speaker.end {
		align-self: flex-end;
		gap: 6px;
	}
	.name {
		overflow: hidden;
		white-space: nowrap;
		text-overflow: ellipsis;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
	.note {
		white-space: nowrap;
	}
</style>
