<!-- The computer a thing is on, only when it is not this one; away is said in the chip. -->
<script lang="ts">
	import { useNow } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { computers } from "./computers.svelte.ts";
	import { shownLink } from "./view.ts";

	let { id }: { id: string | null | undefined } = $props();

	const c = $derived(computers.elsewhere(id));
	const clock = useNow(1000);
	const away = $derived(c ? shownLink(c, clock.now) === "away" : false);
</script>

{#if c}
	<span class="tag" class:away title={away ? m.computers_tag_away({ name: c.name }) : c.name}>
		<span class="name">{c.name}</span>
		{#if away}<span class="state">{m.computers_state_away()}</span>{/if}
	</span>
{/if}

<style>
	.tag {
		display: inline-flex;
		align-items: center;
		gap: 4px;
		flex: 0 1 auto;
		min-width: 0;
		max-width: 16ch;
		padding: 0 5px;
		border: 0.5px solid var(--ca-outline-default);
		border-radius: 4px;
		font-size: 10.5px;
		line-height: 15px;
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.away {
		border-style: dashed;
		border-color: var(--ca-semantic-error);
	}
	.state {
		color: var(--ca-semantic-error);
		flex: none;
	}
</style>
