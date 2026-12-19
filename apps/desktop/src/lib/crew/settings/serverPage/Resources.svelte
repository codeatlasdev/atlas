<!-- Resources of a crew server: what its crewmates may use (memory, CPU, disk, how long a heavy job holds a slot), then what they run in (the screenshot browsers and the toolchains). -->
<script lang="ts">
	import { onMount } from "svelte";
	import OwnerOnlyRow from "#lib/crew/join/OwnerOnlyRow.svelte";
	import BrowsersRow from "#lib/crew/settings/BrowsersRow.svelte";
	import ResourcesRows from "#lib/crew/settings/ResourcesRows.svelte";
	import ToolchainRow from "#lib/crew/settings/ToolchainRow.svelte";
	import { loadMemoryBudget, type MemoryBudget } from "#lib/crew/settings/crewSettings.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { formatBytes } from "#lib/viewers/kind.ts";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, name }: { hostKey: string; name: string } = $props();

	let budget = $state<MemoryBudget | null>(null);

	onMount(() => {
		loadMemoryBudget(hostKey).then(
			(b) => (budget = b),
			() => {},
		);
	});
</script>

<Group title={m.settings_registry_crew_server_group_limits()}>
	{#if budget}
		<Row
			id="crew-memory-budget"
			label={m.settings_agents_crew_memory_label()}
			description={budget.over ? m.settings_agents_crew_memory_over() : m.settings_agents_crew_memory_hint()}
		>
			<span class="status" class:over={budget.over}>
				{budget.caps_sum === 0
					? budget.mem_total === null
						? m.settings_agents_crew_memory_none()
						: m.settings_agents_crew_memory_none_of({ total: formatBytes(budget.mem_total) })
					: budget.mem_total === null
						? m.settings_agents_crew_memory_sum_only({ sum: formatBytes(budget.caps_sum) })
						: m.settings_agents_crew_memory_sum({
								sum: formatBytes(budget.caps_sum),
								total: formatBytes(budget.mem_total),
							})}
			</span>
		</Row>
	{/if}
	<ResourcesRows {hostKey} />
</Group>

<Group title={m.settings_registry_crew_server_group_environment()}>
	{#if crew.isJoined(hostKey)}
		<OwnerOnlyRow {hostKey} {name} id="crew-browsers" />
	{:else}
		<BrowsersRow {hostKey} />
		<ToolchainRow {hostKey} />
	{/if}
</Group>

<style>
	.status {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.status.over {
		color: var(--ca-semantic-error);
	}
</style>
