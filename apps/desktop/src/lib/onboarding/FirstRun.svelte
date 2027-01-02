<script lang="ts">
	import { Dialog } from "@codeatlasdev/ui";
	import { store } from "#lib/stores/projects.svelte.ts";
	import { escapeEvent, primaryEvent } from "./flow.ts";
	import Welcome from "./Welcome.svelte";
	import { onboarding } from "./state.svelte.ts";
	import { welcome } from "./firstRunState.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	// A project showing up through any other path (CLI, the sidebar) ends the welcome.
	// Paths through the screen itself go on to its last step.
	let handedOff = false;
	// Mounted = the overlay owns the flow (see `welcome.overlay`); the flag drops when the overlay goes away.
	$effect(() => {
		welcome.overlay = true;
		return () => {
			welcome.overlay = false;
		};
	});
	$effect(() => {
		if (!store.projects.length || handedOff || welcome.adding || welcome.phase !== "welcome") return;
		handedOff = true;
		void finish();
	});

	/** What is next is the message box of the project: the tour waits in Help for whoever wants it. */
	async function finish() {
		welcome.send({ t: "skip" });
		await onboarding.finishWelcome();
	}

	/** Esc (the layer's) backs out one step. */
	function escape() {
		const ev = escapeEvent(welcome.phase);
		if (!ev) return;
		if (ev.t === "cancel") void welcome.cancelScan();
		else void finish();
	}

	/** Enter runs the step's primary action unless a control already has focus. */
	function onkeydown(e: KeyboardEvent) {
		if (e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return;
		if (e.key !== "Enter") return;
		if ((e.target as HTMLElement | null)?.closest("button, input, a, [role=checkbox]")) return;
		const act = primaryEvent(welcome.phase);
		if (!act) return;
		e.preventDefault();
		if (act === "scan") void welcome.scan();
		else if (act === "init") void welcome.addFolder();
		else if (act === "add") void welcome.addChosen();
		else void welcome.begin?.();
	}
</script>

<svelte:window {onkeydown} />

<Dialog
	bind:open={() => true, escape}
	chromeless
	size="full"
	class="first-run"
	title={m.onboarding_welcome_dialog()}
>
	<div class="first">
		<div class="drag" data-tauri-drag-region></div>
		<Welcome onfinish={() => void finish()} onskip={() => void finish()} />
	</div>
</Dialog>

<style>
	/* Opaque: a full-window blur recomposites the transparent window on every frame beneath it. */
	:global(dialog.ca-dialog.first-run) {
		background: var(--ca-surface-base);
		animation: none;
		padding: 0;
		border: 0;
		backdrop-filter: none;
		-webkit-backdrop-filter: none;
	}
	:global(dialog.ca-dialog.first-run::backdrop) {
		backdrop-filter: none;
		-webkit-backdrop-filter: none;
	}
	.first {
		position: relative;
		height: 100%;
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
