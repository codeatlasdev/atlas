<script lang="ts">
	import { onMount } from "svelte";
	import { IDE, named, register } from "#lib/keymap.svelte.ts";
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import Lazy from "#lib/components/Lazy.svelte";
	import Contain from "#lib/errors/Contain.svelte";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { onboarding } from "./state.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	onMount(() => {
		void onboarding.init();
		const stop = onboarding.observe();
		const unregister = register(
			named([
				{
					id: "atlas::Help",
					on: IDE,
					label: () => m.onboarding_help_settings_help(),
					run: () => (onboarding.helpOpen = true),
				},
				{
					id: "atlas::KeyboardShortcuts",
					on: IDE,
					label: () => m.onboarding_shortcuts_keyboard_shortcuts(),
					run: () => (onboarding.shortcutsOpen = true),
				},
				{
					id: "atlas::TakeTour",
					on: IDE,
					label: () => m.shell_commands_take_the_tour(),
					run: () => onboarding.startTour(),
				},
				{
					id: "atlas::ShowChecklist",
					on: IDE,
					label: () => m.shell_commands_show_checklist(),
					run: () => void onboarding.showChecklist(),
				},
			]),
		);
		return () => {
			stop();
			unregister();
		};
	});

	/** `?` outside text fields opens the cheat sheet (⌘/ is bound through the keymap). */
	function onkeydown(e: KeyboardEvent) {
		if (e.key !== "?" || e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return;
		const t = e.target as HTMLElement | null;
		if (t?.closest("input, textarea, select, [contenteditable], .xterm, .cm-editor, [data-terminal]")) return;
		e.preventDefault();
		onboarding.shortcutsOpen = !onboarding.shortcutsOpen;
	}

	// The tour spotlights the worktree view: leave agents and dashboard, and show what its steps point at (a hidden
	// sidebar, a closed left side or a zoomed pane would drop those steps).
	$effect(() => {
		if (!onboarding.tourOpen) return;
		ws.view = "worktree";
		docks.sidebar = true;
		docks.left = true;
		docks.zoomed = false;
	});
</script>

<svelte:window {onkeydown} />

<Contain where="Onboarding" variant="overlay" identity={`${onboarding.helpOpen}${onboarding.shortcutsOpen}`}>
	<!-- The welcome and the tour run once in a person's life: their code and their copy load when they are first shown. -->
	<!-- A crewmate's or a server's screen has its own first steps: these three wait for the person to leave it. -->
	{#if ws.view !== "crew"}
		{#if onboarding.firstRun}<Lazy load={() => import("./FirstRun.svelte")} props={{}} />{/if}
		{#if onboarding.tourOpen}<Lazy load={() => import("./Tour.svelte")} props={{}} />{/if}
		{#if onboarding.loaded && !onboarding.state.checklist.dismissed}
			<Lazy load={() => import("./Checklist.svelte")} props={{}} />
		{/if}
	{/if}
	{#if onboarding.helpOpen}<Lazy load={() => import("./Help.svelte")} props={{}} />{/if}
	{#if onboarding.shortcutsOpen}<Lazy load={() => import("./Shortcuts.svelte")} props={{}} />{/if}
</Contain>
