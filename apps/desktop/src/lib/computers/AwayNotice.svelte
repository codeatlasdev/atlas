<!--
	Over what belongs to a computer that is away: what is shown stays readable, the line says since when and that the
	work may be going on there. A break under 5 s shows nothing.
-->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import { useNow } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { retry } from "./actions.ts";
	import { computers } from "./computers.svelte.ts";
	import ComputerMark from "./ComputerMark.svelte";
	import { shownLink, sinceWords } from "./view.ts";

	let { id }: { id: string | null | undefined } = $props();

	const c = $derived(computers.elsewhere(id));
	const clock = useNow(1000);
	const link = $derived(c ? shownLink(c, clock.now) : "live");
</script>

{#if c && (link === "away" || link === "update_needed")}
	<div class="away" role="status">
		<ComputerMark {link} size="sm" />
		<span class="text">
			{#if link === "update_needed"}
				{m.computers_notice_update({ name: c.name })}
			{:else if c.since === undefined}
				{m.computers_notice_away({ name: c.name })}
			{:else}
				{m.computers_notice_away_since({ name: c.name, time: sinceWords(c.since, clock.now) })}
			{/if}
		</span>
		{#if link === "away"}
			<Button size="sm" variant="outlined" onclick={() => retry(c.id)}>{m.computers_try_again()}</Button>
		{/if}
	</div>
{/if}

<style>
	.away {
		display: flex;
		align-items: center;
		gap: 10px;
		flex: none;
		padding: 6px 12px;
		font-size: 12px;
		line-height: 1.4;
		color: var(--ca-text-primary);
		background: color-mix(in oklab, var(--ca-semantic-error) 10%, transparent);
		border-bottom: 0.5px solid var(--ca-outline-subtle);
	}
	.text {
		flex: 1;
		min-width: 0;
	}
</style>
