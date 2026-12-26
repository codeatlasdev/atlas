<!--
  Permissions of a crew server: the mode new crewmates start in, and whether Bypass and Full bypass exist at all. The
  mode picker goes back to the saved mode when the change is not made (Full bypass declined, or refused by the server).
-->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, Select, Switch, toast } from "@codeatlasdev/ui";
	import { api, errText } from "#lib/api.ts";
	import { CREW_ANCHORS, CREW_DOCS_URL } from "#lib/crew/onboarding/docsLinks.ts";
	import { modeLabel, selectableModes, type CrewPolicy } from "#lib/crew/permissionMode.ts";
	import { savePolicy } from "#lib/crew/settings/serverPage/policy.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { hostKey }: { hostKey: string } = $props();

	const policy = $derived(crew.policyOf(hostKey));
	// The picker's own value: it follows the saved mode, and is put back to it when a change is not saved.
	let mode = $state<string>("ask");
	$effect(() => {
		mode = policy.default_approval;
	});

	onMount(() => {
		void crew.loadPolicy(hostKey);
	});

	async function chooseMode(value: string) {
		const saved = await savePolicy(hostKey, { default_approval: value as CrewPolicy["default_approval"] });
		if (!saved) mode = crew.policyOf(hostKey).default_approval;
	}
</script>

<Group title={m.settings_registry_crew_server_group_new_crewmates()}>
	<Row
		id="crew-default-mode"
		label={m.crew_permission_default_label()}
		description={m.crew_permission_default_hint()}
	>
		<div class="select">
			<Select
				size="sm"
				aria-label={m.crew_permission_default_label()}
				bind:value={mode}
				options={selectableModes(policy).map((v) => ({ value: v, label: modeLabel(v) }))}
				onchange={(v) => void chooseMode(v)}
			/>
		</div>
	</Row>
	<Row
		id="crew-allow-bypass"
		label={m.crew_permission_allow_bypass_label()}
		description={m.crew_permission_allow_bypass_hint()}
	>
		<Switch
			aria-label={m.crew_permission_allow_bypass_label()}
			checked={policy.allow_bypass}
			onchange={(v) => void savePolicy(hostKey, { allow_bypass: v })}
		/>
	</Row>
	<Row id="crew-allow-full-bypass" label={m.fullbypass_allow_label()} description={m.fullbypass_allow_hint()}>
		<Switch
			aria-label={m.fullbypass_allow_label()}
			checked={policy.allow_full_bypass}
			onchange={(v) => void savePolicy(hostKey, { allow_full_bypass: v })}
		/>
	</Row>
	<Row
		id="crew-policy"
		label={m.settings_registry_crew_server_policy_label()}
		description={m.settings_registry_crew_server_policy_description()}
	>
		<Button
			size="sm"
			variant="ghost"
			onclick={() =>
				void api.openUrl(`${CREW_DOCS_URL}#${CREW_ANCHORS.policy}`).catch((e) => toast.error(errText(e)))}
		>
			{m.settings_registry_crew_server_policy_open()}
		</Button>
	</Row>
</Group>

<style>
	.select {
		width: 180px;
	}
</style>
