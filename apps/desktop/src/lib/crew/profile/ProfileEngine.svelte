<!-- The engine a crewmate runs on and, where the engine takes one, its model: chosen here, saved when the field is left. -->
<script lang="ts">
	import { Select, Skeleton } from "@codeatlasdev/ui";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { errText } from "#lib/api.ts";
	import type { Crewmate, SessionMode } from "#lib/crew.ts";
	import InlineField from "#lib/crew/profile/InlineField.svelte";
	import {
		continues,
		engineKindOf,
		modelEditable,
		effectiveThinking,
		thinkingClamped,
		thinkingLevels,
	} from "#lib/crew/profile/engine.ts";
	import { sessionOptions } from "#lib/crew/profile/sessionOptions.ts";
	import { readyEngines } from "#lib/crew/readyEngines.ts";
	import { readProviderConfig } from "#lib/crew/remoteAgent.ts";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import SaveStatus from "#lib/crew/settings/SaveStatus.svelte";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		crewmate,
		settings,
		agentLabel,
		hostKey,
	}: { crewmate: Crewmate; settings: CrewmateSettings; agentLabel: string; hostKey: string } = $props();

	const editable = $derived(modelEditable(crewmate));
	const kind = $derived(engineKindOf(crewmate));
	// Only the engines the server can run right now, and always the one it runs on already. A remote AG-UI engine is
	// not one of them: it is set up in the crewmate's settings.
	const switchable = $derived(builtinAgent(kind) !== undefined);
	const levels = $derived(thinkingLevels(crewmate));
	const sessionCap = $derived(crew.servers.find((h) => h.key === hostKey)?.sessionCap === true);
	const subjectCap = $derived(crew.servers.find((h) => h.key === hostKey)?.sessionSubjectCap === true);
	// What the select shows: the choice just made until the server answers (a refusal puts the saved one back).
	let picked = $state<SessionMode | null>(null);
	const sessionMode = $derived<SessionMode>(picked ?? crewmate.session ?? "fresh");

	/** null while the server is asked; an unreachable server leaves only the current engine. */
	let ready = $state<string[] | null>(null);
	let readError = $state("");
	$effect(() => {
		const key = hostKey;
		if (!switchable) return;
		ready = null;
		readError = "";
		let live = true;
		readyEngines(key)
			.then((r) => live && (ready = r))
			.catch((e) => {
				if (!live) return;
				ready = [];
				readError = errText(e);
			});
		return () => (live = false);
	});
	const options = $derived(
		[...new Set([kind, ...(ready ?? [])])].map((id) => ({ id, label: builtinAgent(id)?.label ?? id })),
	);

	// The model the server's own custom provider uses, offered as a one-click choice (the provider is per server).
	let providerModel = $state("");
	$effect(() => {
		const key = hostKey;
		const agent = kind;
		providerModel = "";
		if (!modelEditable({ agent, engine: { kind: agent } })) return;
		let live = true;
		readProviderConfig(key, agent)
			.then((p) => live && (providerModel = p?.model ?? ""))
			.catch(() => {});
		return () => (live = false);
	});
</script>

<section class="card rows">
	<div class="row">
		<div class="row-text">
			<span class="row-label">
				{m.crew_settings_crewmate_dialog_engine()}
				<SaveStatus field={settings.engineField} />
			</span>
			<span class="row-hint">
				{#if readError}
					{m.crew_profile_engine_unreachable({ reason: readError })}
				{:else if switchable && ready !== null && ready.filter((id) => id !== kind).length === 0}
					{m.crew_profile_engine_only_one({ name: crewmate.name })}
				{:else}
					{m.crew_settings_engine_section_the_coding_agent_that_runs({ name: crewmate.name })}
				{/if}
			</span>
		</div>
		{#if !switchable}
			<span class="row-value">{agentLabel}</span>
		{:else if ready === null}
			<Skeleton variant="rounded" height={28} width={120} />
		{:else}
			<select
				class="field-select"
				aria-label={m.crew_settings_crewmate_dialog_engine()}
				value={kind}
				disabled={options.length < 2 || settings.engineField.status === "saving"}
				onchange={(e) => {
					const el = e.currentTarget;
					void settings.saveEngine(crewmate, hostKey, el.value).then((ok) => {
						if (!ok) el.value = kind;
					});
				}}
			>
				{#each options as o (o.id)}<option value={o.id}>{o.label}</option>{/each}
			</select>
		{/if}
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
				{#if providerModel && providerModel !== settings.model}
					<button
						class="suggest"
						onclick={() => {
							settings.model = providerModel;
							void settings.saveModel(crewmate);
						}}
					>
						{m.crew_profile_model_use_provider({ model: providerModel })}
					</button>
				{/if}
			</div>
		{:else if crewmate.engine?.model}
			<span class="row-value">{crewmate.engine.model}</span>
		{/if}
	</div>
	{#if levels.length > 0}
		<div class="row">
			<div class="row-text">
				<span class="row-label">
					{m.crew_profile_thinking_label()}
					<SaveStatus field={settings.thinkingField} />
				</span>
				<span class="row-hint">
					{m.crew_profile_thinking_hint()}
					{#if thinkingClamped(crewmate)}
						{m.crew_profile_thinking_clamped({
							level: crewmate.engine?.observed?.thinking ?? "",
							set: crewmate.engine?.thinking ?? "",
						})}
					{:else if effectiveThinking(crewmate)}
						{m.crew_profile_thinking_runs_at({ level: effectiveThinking(crewmate) ?? "" })}
					{/if}
				</span>
			</div>
			<select
				class="field-select"
				aria-label={m.crew_profile_thinking_label()}
				value={crewmate.engine?.thinking ?? ""}
				disabled={settings.thinkingField.status === "saving"}
				onchange={(e) => {
					const el = e.currentTarget;
					void settings.saveThinking(crewmate, el.value).then((ok) => {
						if (!ok) el.value = crewmate.engine?.thinking ?? "";
					});
				}}
			>
				<option value="">{m.crew_profile_thinking_default()}</option>
				{#each levels as level (level)}<option value={level}>{level}</option>{/each}
			</select>
		</div>
	{/if}
	{#if sessionCap && continues(crewmate)}
		<div class="row">
			<div class="row-text">
				<span class="row-label">
					{m.crew_profile_session_label()}
					<SaveStatus field={settings.sessionField} />
				</span>
				<span class="row-hint">
					{sessionMode === "per_subject"
						? m.crew_profile_session_subject_hint()
						: m.crew_profile_session_hint()}
				</span>
			</div>
			<div class="session-select">
				<Select
					size="sm"
					aria-label={m.crew_profile_session_label()}
					options={sessionOptions({ subject: subjectCap || crewmate.session === "per_subject" })}
					bind:value={() => sessionMode, (v) => (picked = v as SessionMode)}
					disabled={settings.sessionField.status === "saving"}
					onchange={(v) => {
						void settings.saveSession(crewmate, v as SessionMode).then(() => (picked = null));
					}}
				/>
			</div>
		</div>
	{/if}
</section>

<style>
	.model {
		flex: none;
		width: 220px;
		padding-left: 8px;
		display: flex;
		flex-direction: column;
		gap: 4px;
	}
	.suggest {
		align-self: flex-start;
		border: 0;
		background: none;
		padding: 2px 4px;
		font-size: 11.5px;
		color: var(--ca-brand-main);
		cursor: pointer;
		border-radius: 4px;
	}
	.suggest:hover {
		text-decoration: underline;
	}
	.suggest:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.session-select {
		flex: none;
		width: 240px;
	}
	.field-select {
		font: inherit;
		font-size: 13px;
		padding: 5px 8px;
		border-radius: 8px;
		border: 0.5px solid var(--ca-outline-subtle);
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
	}
</style>
