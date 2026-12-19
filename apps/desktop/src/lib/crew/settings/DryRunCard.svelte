<!--
  Preview a change, on a crew server's page: pick a crewmate, then try a policy change on a recording of one of its tasks
  that already happened (`DryRunSection`: nothing runs, nothing is spent, nothing is applied). A recording belongs to a
  crewmate, so the page asks which; a server that cannot rehearse a change (no `crew_dry_run`) says so.
-->
<script lang="ts">
	import { Select } from "@codeatlasdev/ui";
	import { hasDryRun } from "#lib/crew/dryRun.ts";
	import DryRunSection from "#lib/crew/settings/DryRunSection.svelte";
	import "#lib/crew/settings/settings.css";
	import { hostCall } from "#lib/host.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { hostKey }: { hostKey: string } = $props();

	const crewmates = $derived(crew.servers.find((h) => h.key === hostKey)?.crewmates ?? []);
	/** `null` while the server has not said; `false` for a server that cannot rehearse a change. */
	let capable = $state<boolean | null>(null);
	let picked = $state("");
	const crewmate = $derived(crewmates.find((c) => c.id === picked) ?? crewmates[0]);

	$effect(() => {
		const key = hostKey;
		capable = null;
		hostCall("info", { host: key }).then(
			(info) => (capable = hasDryRun(info)),
			() => (capable = false),
		);
	});
</script>

<Group title={m.crew_dry_run_title()}>
	<Row
		id="crew-dry-run"
		stack
		label={m.crew_dry_run_title()}
		description={capable === false
			? m.crew_server_page_dry_run_unsupported()
			: crewmates.length === 0
				? m.crew_server_page_dry_run_no_crewmates()
				: m.settings_registry_crew_server_dry_run_description()}
	>
		{#if capable && crewmate}
			<div class="who">
				<Select
					size="sm"
					width="full"
					label={m.crew_server_page_dry_run_crewmate()}
					hideLabel
					value={crewmate.id}
					options={crewmates.map((c) => ({ value: c.id, label: c.name }))}
					onchange={(v) => (picked = v)}
				/>
			</div>
		{/if}
	</Row>
</Group>

{#if capable && crewmate}
	<div class="crewmate-settings">
		{#key crewmate.id}
			<DryRunSection {crewmate} {hostKey} />
		{/key}
	</div>
{/if}

<style>
	.who {
		width: 100%;
	}
</style>
