<script module lang="ts">
	const DISMISSED = "atlas.place.inviteDismissed";
	export const inviteDismissed = () => localStorage.getItem(DISMISSED) === "1";
</script>

<script lang="ts">
	/** One row that says how to get the first crewmate, until the person has one or says no. */
	import { Button } from "@codeatlasdev/ui";
	import { X } from "@lucide/svelte";
	import type { ProjectView } from "#lib/api.ts";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import FaceMark from "#lib/crew/FaceMark.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import { hostingPlaces } from "#lib/place/places.ts";

	let { project, ondismiss }: { project: ProjectView; ondismiss: () => void } = $props();

	function dismiss() {
		localStorage.setItem(DISMISSED, "1");
		ondismiss();
	}
	/** On this computer when it can host one, else on the first server that can; with neither, a server comes first. */
	async function firstCrewmate() {
		const [first] = await hostingPlaces();
		if (!first) return crewOnboarding.openAt("connect");
		await recruit.start({ hostKey: first.id, project: { name: project.name, path: project.root } });
	}
</script>

<aside class="invite">
	<FaceMark seed="nami" state="idle" size={28} />
	<p>{m.place_invite_body()}</p>
	<Button size="sm" variant="outlined" onclick={() => void firstCrewmate()}>
		{m.crew_workspace_sidebar_header_new_crewmate()}
	</Button>
	<button class="dismiss" aria-label={m.common_action_close()} onclick={dismiss}>
		<X size={14} />
	</button>
</aside>

<style>
	.invite {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 10px;
		border-radius: 12px;
		border: 0.5px solid var(--ca-outline-subtle);
	}
	.invite p {
		flex: 1;
		min-width: 0;
		margin: 0;
		font-size: 12.5px;
		color: var(--ca-text-secondary);
	}
	.dismiss {
		display: inline-flex;
		flex: none;
		align-items: center;
		justify-content: center;
		width: 26px;
		height: 26px;
		border: 0;
		border-radius: 7px;
		background: none;
		color: var(--ca-text-secondary);
	}
	.dismiss:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
</style>
