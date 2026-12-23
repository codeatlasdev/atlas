<script lang="ts">
	import { store } from "#lib/stores/projects.svelte.ts";
	import { escapeEvent, primaryEvent } from "./flow.ts";
	import Deck from "./deck/Deck.svelte";
	import { onboarding } from "./state.svelte.ts";
	import { welcome } from "./welcome.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	// A project showing up through any other path (CLI, the sidebar) ends the welcome and starts the tour, as before.
	// Paths through the deck itself walk the guided flow and hand off from its last step.
	let handedOff = false;
	// Mounted = the overlay owns the flow (see `welcome.overlay`); the flag drops when the overlay goes away.
	$effect(() => {
		welcome.overlay = true;
		return () => {
			welcome.overlay = false;
		};
	});
	/** The deck reached its project steps: Enter/Esc drive the flow from here on (before, the deck owns the keys). */
	let atProjects = $state(false);
	$effect(() => {
		if (!store.projects.length || handedOff || welcome.adding || welcome.phase !== "welcome") return;
		handedOff = true;
		void finish();
	});

	async function finish() {
		welcome.send({ t: "skip" });
		await onboarding.finishWelcome();
		setTimeout(() => onboarding.startTour(), 600);
	}

	function skip() {
		welcome.send({ t: "skip" });
		void onboarding.finishWelcome();
	}

	/** Esc backs out one step; Enter runs the step's primary action unless a control already has focus. */
	function onkeydown(e: KeyboardEvent) {
		if (e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return;
		if (e.key === "Escape") {
			const ev = escapeEvent(welcome.phase);
			if (!ev) return;
			e.preventDefault();
			if (ev.t === "cancel") void welcome.cancelScan();
			else skip();
			return;
		}
		if (!atProjects || e.key !== "Enter") return;
		if ((e.target as HTMLElement | null)?.closest("button, input, a, [role=checkbox]")) return;
		const act = primaryEvent(welcome.phase);
		if (!act) return;
		e.preventDefault();
		if (act === "scan") void welcome.scan();
		else if (act === "init") void welcome.initFolder();
		else if (act === "add") void welcome.addChosen();
		else void finish();
	}
</script>

<svelte:window {onkeydown} />

<div class="first" data-native-cover role="dialog" aria-label={m.onboarding_welcome_to_atlas()}>
	<div class="drag" data-tauri-drag-region></div>
	<Deck bind:atProjects onfinish={() => void finish()} onskip={skip} />
</div>

<style>
	.first {
		position: fixed;
		inset: 0;
		z-index: 80;
		/* Opaque: a full-window blur recomposites the transparent window on every frame beneath it. */
		background: var(--ca-surface-base);
		animation: fade 320ms cubic-bezier(0.2, 0.8, 0.2, 1);
	}
	.drag {
		position: absolute;
		inset: 0 0 auto 0;
		height: 40px;
		z-index: 3;
	}
	@keyframes fade {
		from {
			opacity: 0;
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.first {
			animation: none;
		}
	}
</style>
