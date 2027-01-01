<!--
	The time limit per task, where it is shown: "Change" reads the policy files, says whose limit moves too, and saves.
-->
<script lang="ts">
	import { Button, NumberField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { loadSections, saveSections, writesFor, type Section } from "./wallLimit.ts";

	let { hostKey, crewmateId, minutes }: { hostKey: string; crewmateId: string; minutes: number } = $props();

	let sections = $state<Section[]>();
	let value = $state<number | null>(null);
	let busy = $state(false);

	const writes = $derived(sections && value && value !== minutes ? writesFor(sections, value) : []);

	async function run(work: () => Promise<void>) {
		busy = true;
		try {
			await work();
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const open = () =>
		run(async () => {
			sections = await loadSections(hostKey, crewmateId);
			value = minutes;
		});
	const save = () =>
		run(async () => {
			await saveSections(hostKey, writes);
			sections = undefined;
		});
</script>

<div class="wall" data-wall-limit>
	<span class="row-hint">{m.crew_budget_row_wall({ minutes })}</span>
	{#if !sections}
		<Button size="sm" variant="ghost" disabled={busy} onclick={() => void open()}>
			{m.crew_budget_wall_change()}
		</Button>
	{:else}
		<NumberField
			size="sm"
			width="160px"
			hideLabel
			label={m.crew_budget_wall_label()}
			min={1}
			max={1440}
			bind:value
		/>
		<Button variant="outlined" size="sm" disabled={busy || !writes.length} onclick={() => void save()}>
			{m.common_action_save()}
		</Button>
		<Button size="sm" variant="ghost" disabled={busy} onclick={() => (sections = undefined)}>
			{m.common_action_cancel()}
		</Button>
		{#if writes.some((s) => s.scope === "crew")}
			<span class="row-hint warn">{m.crew_budget_wall_every_crewmate()}</span>
		{:else if writes.some((s) => s.scope === "team")}
			<span class="row-hint warn">{m.crew_budget_wall_whole_team()}</span>
		{/if}
	{/if}
</div>

<style>
	.wall {
		display: flex;
		flex-wrap: wrap;
		align-items: center;
		gap: 4px 8px;
	}
	.row-hint {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.warn {
		flex-basis: 100%;
		color: var(--ca-semantic-warning);
	}
</style>
