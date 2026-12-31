<script lang="ts">
	/**
	 * Settings > Atlas Crew: what belongs to THIS computer (the dictation key, the
	 * sounds, the celebrations, and the Crew's help: what is new and the tour, found here with no server). Nothing here writes to a server: the crew servers are on the Computers page, and each server's own settings are a page of the
	 * Crew workspace. The dialog already titles the page "Atlas Crew": there is no second title here.
	 */
	import { Button, Select, Switch } from "@codeatlasdev/ui";
	import LazyOpen from "#lib/components/LazyOpen.svelte";
	import { whatsNew } from "#lib/crew/whatsNew.svelte.ts";
	import Group from "#lib/settings/Group.svelte";
	import Row from "#lib/settings/Row.svelte";
	import SoundRow from "#lib/crew/settings/SoundRow.svelte";
	import { DICTATION_STROKE } from "#lib/crew/voice/key.ts";
	import { dictationKey, setMode } from "#lib/crew/voice/mode.svelte.ts";
	import { crewLife } from "#lib/crew/life.svelte.ts";
	import type { KeyMode } from "#lib/crew/voice/dictation.svelte.ts";
	import { IS_MAC, label as keyLabel } from "#lib/keys.ts";
	import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	/** The crew servers are listed, added and set up on the Computers page: one list, not two. */
	function openComputers() {
		updates.open = false;
		ws.view = "computers";
	}
</script>

<Group title={m.crew_workspace_sidebar_footer_servers()}>
	<Row id="crew-servers" label={m.place_computers_title()} description={m.computers_tab_description()}>
		<Button size="sm" onclick={openComputers}>{m.common_action_open()}</Button>
	</Row>
</Group>

<!-- i18n-ignore: a product name -->
<Group title="GitHub">
	<Row
		id="crew-github"
		label={m.crew_github_app_simple_title()}
		description={m.crew_github_app_simple_description()}
	>
		<Button
			size="sm"
			variant="ghost"
			onclick={() => {
				updates.open = false;
			}}
		>
			{m.settings_agents_crew_open_workspace()}
		</Button>
	</Row>
</Group>

<Group title={m.crew_voice_settings_title()}>
	<Row
		id="crew-dictation-key"
		label={m.crew_voice_key()}
		description={m.crew_voice_key_hint({ shortcut: keyLabel(DICTATION_STROKE, IS_MAC) })}
	>
		<div class="key-select">
			<Select
				size="sm"
				aria-label={m.crew_voice_key()}
				value={dictationKey.mode}
				options={[
					{ value: "hold", label: m.crew_voice_key_hold() },
					{ value: "tap", label: m.crew_voice_key_tap() },
				]}
				onchange={(v) => setMode(v as KeyMode)}
			/>
		</div>
	</Row>
</Group>

<Group title={m.crew_settings_celebrations_title()}>
	<Row
		id="crew-celebrations"
		label={m.crew_settings_celebrations_label()}
		description={m.crew_settings_celebrations_hint()}
	>
		<Switch
			aria-label={m.crew_settings_celebrations_label()}
			checked={crewLife.celebrations}
			onchange={(v) => crewLife.setCelebrations(v)}
		/>
	</Row>
</Group>

<Group title={m.crew_settings_sounds()}>
	<SoundRow />
</Group>

<Group title={m.crew_workspace_sidebar_footer_help()}>
	<Row
		id="crew-whats-new"
		label={m.crew_workspace_sidebar_footer_whats_new()}
		description={m.settings_agents_crew_whats_new_description()}
	>
		{#if whatsNew.unseen}<span class="news-dot" aria-hidden="true"></span>{/if}
		<Button size="sm" variant="ghost" onclick={() => void whatsNew.open()}>{m.common_action_open()}</Button>
	</Row>
	<Row
		id="crew-onboarding"
		label={m.settings_agents_crew_replay_onboarding()}
		description={m.settings_agents_crew_replay_description()}
	>
		<Button
			size="sm"
			variant="ghost"
			onclick={() => {
				updates.open = false;
				replayCrewOnboarding();
			}}
		>
			{m.settings_agents_crew_replay()}
		</Button>
	</Row>
</Group>
<!-- The page of What's new in the Crew: its code is fetched the first time it is opened. -->
<LazyOpen when={whatsNew.pageOpen} load={() => import("#lib/crew/CrewNews.svelte")} />

<style>
	.news-dot {
		width: 7px;
		height: 7px;
		border-radius: 50%;
		background: var(--ca-brand-main);
	}
	.key-select {
		width: 200px;
	}
</style>
