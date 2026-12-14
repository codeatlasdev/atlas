<script lang="ts">
	import Lazy from "#lib/components/Lazy.svelte";
	import type { CrewmateSettings } from "#lib/crew/settings/settings.svelte.ts";
	import type { SectionId } from "#lib/crew/settings/dialogSections.ts";

	/**
	 * The lazy door of the crewmate settings dialog: its code and its messages load the first time it opens, so the
	 * startup bundle does not carry a dialog nobody has opened (`CrewmateSettingsDialogBody.svelte`).
	 */
	let {
		open = $bindable(false),
		settings,
		section,
	}: { open?: boolean; settings: CrewmateSettings; section?: SectionId } = $props();

	let opened = $state(false);
	$effect(() => {
		if (open) opened = true;
	});
</script>

{#if opened}
	<Lazy
		load={() => import("#lib/crew/settings/CrewmateSettingsDialogBody.svelte")}
		props={{
			get open() {
				return open;
			},
			set open(v: boolean) {
				open = v;
			},
			get settings() {
				return settings;
			},
			get section() {
				return section;
			},
		}}
	/>
{/if}
