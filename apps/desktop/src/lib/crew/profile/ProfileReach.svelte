<!-- How to reach the crewmate besides the chat: Telegram, paired phones and its automations, each linking to where it is set up. -->
<script lang="ts">
	import { Button } from "@codeatlasdev/ui";
	import type { Crewmate } from "#lib/crew.ts";
	import { describeTrigger } from "#lib/crew/automations.ts";
	import { hereForProjects } from "#lib/crew/people/hereFor.ts";
	import { loadReach, type Reach } from "#lib/crew/profile/reach.ts";
	import { m } from "#lib/i18n/m.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";

	let {
		crewmate,
		hostKey,
		onautomations,
		onserver,
	}: {
		crewmate: Crewmate;
		hostKey: string;
		/** Open the Automations section of the crewmate's settings. */
		onautomations: () => void;
		/** Open that section of the crew server's settings page (Telegram and phones belong to the crew server). */
		onserver: (section: "integrations" | "devices") => void;
	} = $props();

	/** An after-crewmate automation stores the crewmate's id: this turns it back into the name. */
	const crewmateName = (id: string) =>
		crew.servers.find((s) => s.key === hostKey)?.crewmates.find((c) => c.id === id)?.name;

	let reach = $state<Reach | null>(null);
	$effect(() => {
		const key = hostKey;
		reach = null;
		let live = true;
		void loadReach(key).then((r) => live && (reach = r));
		return () => (live = false);
	});

	const automations = $derived((crewmate.triggers ?? []).filter((t) => t.enabled));
</script>

<section class="block" aria-labelledby="profile-reach">
	<h2 id="profile-reach">{m.crew_profile_section_reach()}</h2>
	<div class="card rows">
		{#if !hereForProjects(hostKey)}
			<div class="row">
				<div class="row-text">
					<span class="row-label">{m.crew_settings_telegram_row_telegram()}</span>
					<span class="row-hint">
						{#if !reach}
							{m.crew_settings_browsers_row_checking()}
						{:else if !reach.telegram}
							{m.crew_profile_reach_unknown()}
						{:else if reach.telegram.configured}
							{m.crew_settings_telegram_row_connected({ count: reach.telegram.chats })}
						{:else}
							{m.crew_settings_telegram_row_not_set_up()}
						{/if}
					</span>
				</div>
				<Button size="sm" variant="ghost" onclick={() => onserver("integrations")}>
					{m.crew_profile_reach_open_settings()}
				</Button>
			</div>
			<div class="row">
				<div class="row-text">
					<span class="row-label">{m.settings_agents_paired_phones()}</span>
					<span class="row-hint">
						{#if !reach}
							{m.crew_settings_browsers_row_checking()}
						{:else if !reach.phones}
							{m.crew_profile_reach_unknown()}
						{:else if reach.phones.length > 0}
							{reach.phones.join(", ")}
						{:else}
							{m.crew_profile_reach_phones_none()}
						{/if}
					</span>
				</div>
				<Button size="sm" variant="ghost" onclick={() => onserver("devices")}>
					{m.crew_profile_reach_open_settings()}
				</Button>
			</div>
		{/if}
		<div class="row">
			<div class="row-text">
				<span class="row-label">{m.crew_settings_crewmate_dialog_automations()}</span>
				<span class="row-hint">
					{#if automations.length === 0}
						{m.crew_profile_reach_automations_none()}
					{:else}
						{automations.map((t) => describeTrigger(t.kind, t.tz, crewmateName)).join(" · ")}
					{/if}
				</span>
			</div>
			<Button size="sm" variant="ghost" onclick={onautomations}>{m.crew_profile_reach_manage()}</Button>
		</div>
	</div>
</section>

<style>
	.block {
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	h2 {
		margin: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
	}
</style>
