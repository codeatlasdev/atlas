<!-- The engine a crewmate runs on and, where the engine takes one, its model: chosen here, saved when the field is left. -->
<script lang="ts">
	import type { Crewmate } from "#lib/crew.ts";
	import InlineField from "#lib/crew/profile/InlineField.svelte";
	import { modelEditable } from "#lib/crew/profile/engine.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import SaveStatus from "#lib/crew/settings/SaveStatus.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		crewmate,
		settings,
		agentLabel,
	}: { crewmate: Crewmate; settings: CrewmateSettings; agentLabel: string } = $props();

	const editable = $derived(modelEditable(crewmate));
</script>

<section class="card rows">
	<div class="row">
		<div class="row-text">
			<span class="row-label">{m.crew_settings_crewmate_dialog_engine()}</span>
			<span class="row-hint">
				{m.crew_settings_engine_section_the_coding_agent_that_runs({ name: crewmate.name })}
			</span>
		</div>
		<span class="row-value">{agentLabel}</span>
	</div>
	<div class="row">
		<div class="row-text">
			<span class="row-label">
				{m.crew_settings_engine_section_model()}
				<SaveStatus field={settings.modelField} />
			</span>
			<span class="row-hint">
				{editable ? m.crew_profile_model_hint() : m.crew_profile_model_fixed()}
			</span>
		</div>
		{#if editable}
			<div class="model">
				<InlineField
					bind:value={settings.model}
					label={m.crew_settings_engine_section_model()}
					placeholder={m.crew_profile_model_placeholder()}
					dirty={settings.model !== settings.modelSaved}
					onsave={() => void settings.saveModel(crewmate)}
					onrevert={() => settings.revertModel()}
				/>
			</div>
		{:else if crewmate.engine?.model}
			<span class="row-value">{crewmate.engine.model}</span>
		{/if}
	</div>
</section>

<style>
	.model {
		flex: none;
		width: 220px;
		padding-left: 8px;
	}
</style>
