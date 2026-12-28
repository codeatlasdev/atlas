<!--
  The custom provider of an engine (an own API gateway), in Settings > Atlas Crew > a server. It is the config of the
  ENGINE on that server, so it is read and written there: every crewmate on the server that runs the engine uses it. It
  opens filled with what the server has saved (the key is never read back). It is one unit (files written on the server
  plus a connection check), so it keeps an explicit Save and Test.
-->
<script lang="ts">
	import { untrack } from "svelte";
	import { Button, Select, Skeleton, TextField } from "@codeatlasdev/ui";
	import { marked } from "#lib/shell/notice.svelte.ts";
	import { builtinAgent } from "#lib/agentRegistry.ts";
	import { errText } from "#lib/api.ts";
	import ModelPicker from "#lib/crew/ModelPicker.svelte";
	import { ProviderForm } from "#lib/crew/providerForm.svelte.ts";
	import { AGENT_AUTH_TYPE } from "#lib/crew/remoteAgent.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import { m } from "#lib/i18n/m.ts";

	let { hostKey, serverName }: { hostKey: string; serverName: string } = $props();

	const engines = Object.keys(AGENT_AUTH_TYPE);
	const label = (id: string) => builtinAgent(id)?.label ?? id;
	let agentId = $state(engines[0]);
	const form = new ProviderForm();
	let loadError = $state("");

	// Opening, picking another engine, or another server: fill the form from what that server has saved.
	$effect(() => {
		const key = hostKey;
		const agent = agentId;
		untrack(() => {
			loadError = "";
			form.load(key, agent).catch((e) => {
				form.reset();
				loadError = errText(e);
			});
		});
	});

	async function save() {
		if (await form.save(hostKey, agentId))
			marked("saved").success(m.crew_settings_provider_saved({ engine: label(agentId), server: serverName }));
	}
</script>

<Group title={m.crew_settings_engine_section_custom_provider()}>
	<Row
		id="crew-provider"
		stack
		label={m.crew_settings_crewmate_dialog_engine()}
		description={m.crew_settings_provider_scope({ engine: label(agentId), server: serverName })}
	>
		<div class="select">
			<Select
				size="sm"
				width="full"
				value={agentId}
				options={engines.map((id) => ({ value: id, label: label(id) }))}
				onchange={(v) => (agentId = String(v))}
			/>
		</div>
	</Row>
	{#if form.loading}
		<div class="form" role="status" aria-label={m.common_state_loading()}>
			<Skeleton variant="rounded" height={34} />
			<Skeleton variant="rounded" height={34} />
			<Skeleton variant="rounded" height={34} />
		</div>
	{:else}
		<div class="form">
			{#if loadError}
				<p class="error" role="alert">{m.crew_settings_provider_load_failed({ reason: loadError })}</p>
			{:else}
				<p class="hint">
					{form.configured
						? m.crew_settings_provider_configured()
						: m.crew_settings_engine_section_optional_route_this_engine_through()}
				</p>
			{/if}
			<!-- i18n-ignore: an example gateway URL, not prose -->
			<TextField
				label={m.crew_settings_engine_section_base_url()}
				type="url"
				placeholder="https://openrouter.ai/api/v1"
				bind:value={form.baseUrl}
			/>
			{#if agentId !== "claude"}
				<Select
					label={m.crew_settings_engine_section_api_format()}
					value={form.format}
					onchange={(v) => (form.format = v as typeof form.format)}
					options={[
						{ value: "openai", label: m.crew_settings_engine_section_openai_compatible() },
						{ value: "anthropic", label: m.crew_settings_engine_section_anthropic_compatible() },
					]}
				/>
			{/if}
			<!-- i18n-ignore: the prefix of an API key, not prose -->
			<TextField
				label={m.crew_settings_engine_section_api_key()}
				type="password"
				placeholder="sk-…"
				bind:value={form.apiKey}
			/>
			<div class="field">
				<span>{m.crew_settings_engine_section_model()}</span>
				<ModelPicker baseUrl={form.baseUrl} apiKey={form.apiKey} bind:value={form.model} />
			</div>
			{#if form.testResult}
				<p class="result" class:ok={form.testResult.ok} role="status">{form.testResult.text}</p>
			{/if}
			{#if form.saveError}<p class="error" role="alert">{form.saveError}</p>{/if}
			<div class="buttons">
				<Button size="sm" variant="ghost" disabled={!form.canTest} onclick={() => void form.test()}>
					{form.testing
						? m.crew_settings_engine_section_testing()
						: m.crew_settings_engine_section_test_connection()}
				</Button>
				<Button size="sm" variant="outlined" disabled={!form.canSave} onclick={() => void save()}>
					{form.saving ? m.common_state_saving() : m.crew_settings_engine_section_save_provider()}
				</Button>
			</div>
		</div>
	{/if}
</Group>

<style>
	.select {
		width: 100%;
	}
	.form {
		display: flex;
		flex-direction: column;
		gap: 12px;
		padding: 13px 16px;
	}
	.field {
		display: flex;
		flex-direction: column;
		gap: 4px;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.hint {
		margin: 0;
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.error,
	.result {
		margin: 0;
		font-size: 12px;
		color: var(--ca-semantic-error, #ef4444);
	}
	.result.ok {
		color: var(--ca-semantic-success, #22c55e);
	}
	.buttons {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
</style>
