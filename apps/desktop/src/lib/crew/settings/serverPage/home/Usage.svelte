<!-- The health of a server beyond its version: the memory promised to crewmates and the plan windows already read. -->
<script lang="ts">
	import { untrack } from "svelte";
	import PlanWindows from "#lib/crew/plan/PlanWindows.svelte";
	import { plans } from "#lib/crew/plan/plan.svelte.ts";
	import { planAccount } from "#lib/crew/plan/plan.ts";
	import { loadMemoryBudget, type MemoryBudget } from "#lib/crew/settings/crewSettings.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { formatBytes } from "#lib/viewers/kind.ts";
	import { errText } from "#lib/api.ts";
	import { m } from "#lib/i18n/m.ts";
	import { Button } from "@codeatlasdev/ui";

	let { hostKey, online }: { hostKey: string; online: boolean } = $props();

	/** `undefined`: not read yet; `null`: the server could not say. */
	let budget = $state<MemoryBudget | null | undefined>(undefined);
	let why = $state("");
	$effect(() => {
		if (online)
			untrack(
				() =>
					void loadMemoryBudget(hostKey).then(
						(b) => (budget = b),
						(e) => ((budget ??= null), (why = errText(e))),
					),
			);
	});
	/** Said from the start, so nothing under it moves when the answer arrives. */
	const memory = $derived.by(() => {
		if (budget === undefined) return m.crew_settings_browsers_row_checking();
		if (budget === null) return [m.crew_server_page_home_unread(), why].filter(Boolean).join(" · ");
		const total = budget.mem_total === null ? null : formatBytes(budget.mem_total);
		if (budget.caps_sum === 0)
			return total === null
				? m.settings_agents_crew_memory_none()
				: m.settings_agents_crew_memory_none_of({ total });
		const sum = formatBytes(budget.caps_sum);
		return total === null
			? m.settings_agents_crew_memory_sum_only({ sum })
			: m.settings_agents_crew_memory_sum({ sum, total });
	});
	const readings = $derived((plans.by[hostKey] ?? []).filter((r) => r.windows.length > 0));
</script>

<Group>
	<Row id="home-memory" label={m.settings_agents_crew_memory_label()} description={memory}>
		<Button size="sm" variant="ghost" onclick={() => crewNav.openSettings({ hostKey, section: "resources" })}>
			{m.common_action_open()}
		</Button>
	</Row>
	{#each readings as r (`${r.engine}/${r.account}/${r.crewmate ?? ""}`)}
		<Row id={`home-plan-${r.engine}-${r.account}`} label={planAccount(r)} stack>
			<PlanWindows reading={r} />
		</Row>
	{/each}
</Group>
