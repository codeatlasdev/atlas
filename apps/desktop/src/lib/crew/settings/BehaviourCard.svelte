<!-- Behaviour: one row per setting (permission mode, short replies), words on the left, the select on the right. -->
<script lang="ts">
	import More from "#lib/settings/More.svelte";
	import { Select, Switch } from "@codeatlasdev/ui";
	import type { Crewmate } from "#lib/crew.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import SaveStatus from "#lib/crew/settings/SaveStatus.svelte";
	import { modeLabel, modeLocked, modeOf, selectableModes } from "#lib/crew/permissionMode.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate, settings }: { crewmate: Crewmate; settings: CrewmateSettings } = $props();

	const locked = $derived(modeLocked(crewmate));
	const modes = $derived(selectableModes(crew.policyOf(crew.selected?.hostKey ?? "")));

	// The mode changes under the dialog too (a phone, Telegram, the composer's picker): follow it unless a save is on its way.
	$effect(() => {
		const live = modeOf(crewmate);
		if (settings.modeField.status !== "saving") settings.mode = live;
	});
</script>

<section class="card rows">
	<div class="row">
		<div class="row-text">
			<span class="row-label">
				{m.crew_permission_settings_mode()}
				<SaveStatus field={settings.modeField} />
			</span>
			<span class="row-hint">
				{locked ? m.crew_permission_fixed_reason() : m.crew_permission_settings_mode_hint()}
			</span>
			{#if crewmate.unattended_engine}
				<span class="row-hint warn">{m.crew_permission_unattended_warning()}</span>
			{/if}
			{#if crewmate.engine_unsealed}
				<span class="row-hint warn">{m.crew_permission_engine_unsealed_warning()}</span>
			{/if}
			{#if crewmate.engine_mcp_not_exclusive}
				<span class="row-hint warn">{m.crew_permission_mcp_not_exclusive_warning()}</span>
			{/if}
			{#if crewmate.hook_task_unbound}
				<span class="row-hint warn">{m.crew_permission_hook_unbound_warning()}</span>
			{/if}
		</div>
		<Select
			size="sm"
			width="200px"
			aria-label={m.crew_permission_settings_mode()}
			bind:value={settings.mode}
			disabled={locked}
			options={[
				...modes.map((option) => ({ value: option, label: modeLabel(option) })),
				...(modes.includes(settings.mode) ? [] : [{ value: settings.mode, label: modeLabel(settings.mode) }]),
			]}
			onchange={() => void settings.saveMode(crewmate)}
		/>
	</div>
	<More>
		<div class="row">
			<div class="row-text">
				<span class="row-label">
					{m.crew_settings_behaviour_card_short_replies()}
					<SaveStatus field={settings.shortRepliesField} />
				</span>
				<span class="row-hint">{m.crew_settings_behaviour_card_summarize_long_replies_with_a()}</span>
			</div>
			<Select
				size="sm"
				width="200px"
				aria-label={m.crew_settings_behaviour_card_short_replies_mode()}
				bind:value={settings.shortReplies}
				options={[
					{ value: "crew", label: m.crew_settings_behaviour_card_crew_setting() },
					{ value: "on", label: m.crew_settings_behaviour_card_always() },
					{ value: "off", label: m.crew_settings_behaviour_card_never() },
				]}
				onchange={() => void settings.saveShortReplies(crewmate)}
			/>
		</div>
		<div class="row">
			<div class="row-text">
				<span class="row-label">
					{m.crew_settings_containers_label()}
					<SaveStatus field={settings.containersField} />
				</span>
				<span class="row-hint">{m.crew_settings_containers_hint()}</span>
			</div>
			<Switch
				checked={crewmate.limits?.containers === true}
				aria-label={m.crew_settings_containers_label()}
				onchange={(on) => void settings.saveContainers(crewmate, on)}
			/>
		</div>
	</More>
</section>
