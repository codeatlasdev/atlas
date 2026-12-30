<!-- The computers of one project as menu entries: a computer that cannot take the work says why, never silently left out. -->
<script lang="ts">
	import { DropdownMenuItem, DropdownMenuRadioGroup, DropdownMenuRadioItem } from "@codeatlasdev/ui";
	import { Check, Plus } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { choose, confirmSame } from "./actions.ts";
	import { computers } from "./computers.svelte.ts";
	import ComputerMark from "./ComputerMark.svelte";
	import { choiceKey, sameKey, type RunChoice, type RunOn } from "./runOn.ts";

	let { r, projectId }: { r: RunOn; projectId: string } = $props();

	const from = $derived(store.projects.find((p) => p.id === projectId));

	function pick(computer: string) {
		if (from) void choose(choiceKey(from), computer);
	}

	function useThatOne(choice: RunChoice) {
		if (!from || !choice.suggestion) return;
		void confirmSame(sameKey(from, choice.computer.id), choice.suggestion.id).then(() =>
			pick(choice.computer.id),
		);
	}

	const live = (c: RunChoice) => c.computer.link === "live";
</script>

<!-- A computer that is away stays selectable: choosing it says why work waits, and nothing moves elsewhere. -->
<DropdownMenuRadioGroup value={r.chosen?.computer.id} onValueChange={pick}>
	{#each r.choices as choice (choice.computer.id)}
		<DropdownMenuRadioItem value={choice.computer.id} closeOnSelect>
			<span class="entry">
				<ComputerMark link={choice.computer.link} size="sm" />
				<span class="words">
					<span class="name">{choice.computer.here ? m.computers_this_one() : choice.computer.name}</span>
					{#if choice.blocked}<span class="why">{choice.blocked}</span>{/if}
				</span>
			</span>
		</DropdownMenuRadioItem>
	{/each}
</DropdownMenuRadioGroup>
{#each r.choices.filter((c) => live(c) && !c.project) as choice (choice.computer.id)}
	{#if choice.suggestion}
		<DropdownMenuItem onclick={() => useThatOne(choice)}>
			{#snippet icon()}<Check />{/snippet}
			{m.computers_run_same_project({ name: choice.computer.name })}
		</DropdownMenuItem>
	{:else}
		<DropdownMenuItem onclick={() => (computers.addThere = { computer: choice.computer.id, from: from?.id })}>
			{#snippet icon()}<Plus />{/snippet}
			{m.computers_run_add_there({ name: choice.computer.name })}
		</DropdownMenuItem>
	{/if}
{/each}

<style>
	.entry {
		display: flex;
		align-items: flex-start;
		gap: 8px;
		min-width: 0;
		max-width: 34ch;
	}
	.entry > :global(svg) {
		margin-top: 1px;
	}
	.words {
		display: flex;
		flex-direction: column;
		min-width: 0;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.why {
		font-size: 11px;
		white-space: normal;
		color: var(--ca-text-secondary);
	}
</style>
