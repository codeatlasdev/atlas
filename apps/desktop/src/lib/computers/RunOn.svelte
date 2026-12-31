<!--
	`Run on`: one small control, only with more than one computer. It keeps what was chosen for the project, and when
	the computer cannot take the work it says why beside it: it never moves to this computer by itself.
-->
<script lang="ts">
	import { Button, DropdownMenu } from "@codeatlasdev/ui";
	import { ChevronDown } from "@lucide/svelte";
	import { m } from "#lib/i18n/m.ts";
	import { retry } from "./actions.ts";
	import ComputerMark from "./ComputerMark.svelte";
	import RunOnItems from "./RunOnItems.svelte";
	import { cannotStart, type RunOn } from "./runOn.ts";

	let { r, projectId }: { r: RunOn; projectId: string } = $props();

	const problem = $derived(cannotStart(r));
	const chosen = $derived(r.chosen?.computer);
</script>

{#if r.shown}
	<div class="run">
		<DropdownMenu align="start">
			{#snippet triggerChild(props)}
				<button type="button" {...props} class="pick">
					<span class="dim">{m.computers_run_on()}</span>
					{#if chosen}<ComputerMark link={chosen.link} size="sm" />{/if}
					<b>{!chosen ? m.computers_run_choose() : chosen.here ? m.computers_this_one() : chosen.name}</b>
					<ChevronDown size={12} />
				</button>
			{/snippet}
			<RunOnItems {r} {projectId} />
		</DropdownMenu>
		{#if problem}
			<span class="problem" role="status">{problem}</span>
			{#if chosen && chosen.link === "away"}
				<Button size="sm" variant="ghost" onclick={() => retry(chosen.id)}>{m.computers_try_again()}</Button>
			{/if}
		{/if}
	</div>
{/if}

<style>
	.run {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 4px 10px;
		min-width: 0;
	}
	.pick {
		display: inline-flex;
		align-items: center;
		gap: 6px;
		max-width: 100%;
		height: 26px;
		padding: 0 8px;
		border: 0.5px solid var(--ca-outline-default);
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-primary);
	}
	.pick:hover {
		background: var(--ca-action-hover);
	}
	.pick :global(.mark) {
		position: relative;
		top: -0.75px;
	}
	b {
		font-weight: 600;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
		max-width: 24ch;
	}
	.dim {
		color: var(--ca-text-secondary);
		white-space: nowrap;
	}
	.problem {
		font-size: 12px;
		color: var(--ca-semantic-error);
		min-width: 0;
	}
</style>
