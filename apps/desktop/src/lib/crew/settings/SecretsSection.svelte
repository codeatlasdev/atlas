<!-- Secrets: what the crewmate may read (its own, and its group's) and how each reaches its agent (R8, #705). -->
<script lang="ts">
	import { toast } from "@codeatlasdev/ui";
	import { errText } from "#lib/api.ts";
	import type { Crewmate } from "#lib/crew.ts";
	import SecretsPanel from "#lib/crew/SecretsPanel.svelte";
	import { crewmateSecrets, type CrewmateSecrets } from "#lib/crew/secrets.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	let { crewmate }: { crewmate: Crewmate } = $props();

	const hostKey = $derived(crew.selected?.hostKey ?? "");
	let loaded = $state<CrewmateSecrets | null>(null);
	let loading = $state(true);
	/** The server has no `crewmate_secrets` (from before leases), as opposed to a read that failed. */
	let unsupported = $state(false);
	let error = $state("");

	async function load() {
		try {
			loaded = await crewmateSecrets(hostKey, crewmate.id);
			unsupported = false;
			error = "";
		} catch (e) {
			// A server from before leases has no `crewmate_secrets`: the section says so. Any other failure says why,
			// instead of calling a server that is merely unreachable "older".
			loaded = null;
			unsupported = /unknown command|not a crew command/i.test(errText(e));
			error = unsupported ? "" : errText(e);
			if (!unsupported) toast.error(error);
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		void crewmate.id;
		loading = true;
		void load();
	});
</script>

<section class="card">
	{#if loading}
		<div class="loading">{m.common_state_loading()}</div>
	{:else if error}
		<p class="row-hint" role="alert">{m.crew_secrets_could_not_read({ error })}</p>
	{:else if !loaded || unsupported}
		<p class="row-hint">{m.crew_secrets_unsupported()}</p>
	{:else}
		<SecretsPanel
			{hostKey}
			owner={{ crewmate: crewmate.id }}
			rows={loaded.own}
			inherited={loaded.inherited}
			onchange={load}
		/>
	{/if}
</section>

<style>
	.loading {
		color: var(--ca-text-secondary);
		font-size: 14px;
	}
</style>
