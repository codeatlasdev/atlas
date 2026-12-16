<!-- A crewmate on a remote AG-UI agent (#706): its address, the name of the secret sent as its credential, and how the
     last run went. A crewmate on another engine is offered the switch, but only on a server that has AG-UI. -->
<script lang="ts">
	import { onMount } from "svelte";
	import { Button, TextField, toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import { loadEndpoint, loadEngine, setEngine, useAgent, type AguiEngine } from "#lib/crew/agui.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let { crewmate }: { crewmate: Crewmate } = $props();

	const hostKey = $derived(crew.selected?.hostKey ?? "");
	const on = $derived(crewmate.engine?.kind === "agui");
	let supported = $state(false);
	let engine = $state<AguiEngine | null>(null);
	let url = $state("");
	let secret = $state("");
	let busy = $state(false);

	function take(e: AguiEngine) {
		engine = e;
		url = e.url ?? "";
		secret = e.secret ?? "";
	}

	onMount(() => {
		if (on) {
			supported = true;
			loadEngine(hostKey, crewmate.id)
				.then(take)
				.catch(() => {});
		} else {
			loadEndpoint(hostKey)
				.then(() => (supported = true))
				.catch(() => {});
		}
	});

	async function run(work: () => Promise<AguiEngine>) {
		busy = true;
		try {
			take(await work());
		} catch (e) {
			toast.error(errText(e));
		} finally {
			busy = false;
		}
	}

	const save = () =>
		run(() => setEngine(hostKey, crewmate.id, { url: url.trim(), secret: secret.trim() || null }));
	const use = () => run(() => useAgent(hostKey, crewmate.id, url.trim(), secret.trim()));
</script>

{#if supported}
	<section class="card">
		<div class="card-head">
			<span class="row-label">{m.crew_agui_engine_title()}</span>
		</div>
		<p class="row-hint">{on ? m.crew_agui_engine_hint() : m.crew_agui_engine_use_hint()}</p>
		<div class="form-grid">
			<label for="agui-url">{m.crew_agui_engine_url()}</label>
			<!-- i18n-ignore: an example agent URL, not prose -->
			<TextField id="agui-url" type="url" placeholder="https://agents.example.com/run" bind:value={url} />
			<label for="agui-secret">{m.crew_agui_engine_secret()}</label>
			<TextField id="agui-secret" autocomplete="off" bind:value={secret} />
		</div>
		<p class="row-hint">{m.crew_agui_engine_secret_hint()}</p>
		{#if on}
			<p class="row-hint" class:warn={engine?.status && !engine.status.ok}>
				{#if !engine?.url}
					{m.crew_agui_engine_not_set()}
				{:else if !engine.status}
					{engine.host}
				{:else if engine.status.ok}
					{engine.host} · {m.crew_agui_engine_status_ok()}
				{:else}
					{engine.host} · {m.crew_agui_engine_status_failed({ code: engine.status.code })}
				{/if}
			</p>
		{/if}
		<div class="pane-actions">
			<Button
				size="sm"
				variant="outlined"
				disabled={busy || !url.trim()}
				onclick={() => void (on ? save() : use())}
			>
				{on ? m.crew_agui_engine_save() : m.crew_agui_engine_use()}
			</Button>
		</div>
	</section>
{/if}

<style>
	.form-grid {
		display: grid;
		grid-template-columns: 120px 1fr;
		align-items: center;
		gap: 10px 14px;
		margin-top: 6px;
	}
	.form-grid > label {
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.warn {
		color: var(--ca-semantic-error, #ef4444);
	}
</style>
