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
	let failed = $state(false);

	async function load() {
		try {
			loaded = await crewmateSecrets(hostKey, crewmate.id);
			failed = false;
		} catch (e) {
			// A server from before leases has no `crewmate_secrets`: the section says so instead of a toast.
			failed = true;
			if (!/unknown command|not a crew command/i.test(errText(e))) toast.error(errText(e));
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
	{:else if !loaded || failed}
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
