<script lang="ts">
	/**
	 * A part of a crew view with what answers its buttons in the app, by the same conditions and the same components:
	 * the main column (`ws.view`), the profile and recruit panels, the tour and the page a Back leaves. Without them a
	 * button that only changes a store looks dead.
	 */
	import type { Component } from "svelte";
	import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { updates } from "#lib/stores/updates.svelte.ts";

	let {
		part,
		page,
		...props
	}: {
		part: Component<any>;
		/** The part is a page opened over a crew view (a server's settings). */
		page?: boolean;
		[prop: string]: unknown;
	} = $props();
	const Part = $derived(part);
	ws.view = "crew";
</script>

{#if ws.view !== "crew"}
	<p>{ws.view}</p>
{:else if page && !crewNav.panel}
	<p>Crew</p>
{:else if crewNav.panel?.kind === "recruit"}
	<Lazy
		load={() => import("#lib/crew/recruit/RecruitPanel.svelte")}
		props={{ seed: crewNav.panel, onclose: () => crewNav.closePanel() }}
	/>
{:else if crewNav.panel?.kind === "profile"}
	<Lazy
		load={() => import("#lib/crew/profile/CrewmateProfile.svelte")}
		props={{
			hostKey: crewNav.panel.hostKey,
			crewmateId: crewNav.panel.crewmateId,
			focus: crewNav.panel.focus,
			onclose: () => crewNav.closePanel(),
		}}
	/>
{:else}
	<Part {...props} />
{/if}
{#if crewOnboarding.open}
	<Lazy
		load={() => import("#lib/crew/onboarding/CrewOnboarding.svelte")}
		props={{ ondone: () => (crewOnboarding.open = false) }}
	/>
{/if}
<!-- What the app answers "Settings" with. -->
{#if updates.open}
	<p>Settings</p>
{/if}
