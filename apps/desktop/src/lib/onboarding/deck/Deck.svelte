<script lang="ts">
	/**
	 * First run: a short deck, every scene drawn and animated in the page (SVG + CSS, no video), then the project steps
	 * (Phases) as its last slide. The sky behind it is two soft gradients that cross-fade to each slide's colour.
	 * → / Enter next, ← back, Esc skips (FirstRun owns Esc/Enter once the project steps are showing).
	 */
	import type { Component } from "svelte";
	import { Button } from "@codeatlasdev/ui";
	import { ArrowLeft, ArrowRight } from "@lucide/svelte";
	import { docsPage } from "#lib/crew/onboarding/docsLinks.ts";
	import { ACTIONS } from "../flow.ts";
	import Phases from "../Phases.svelte";
	import { welcome as w } from "../welcome.svelte.ts";
	import Mark from "./Mark.svelte";
	import SceneAgents from "./SceneAgents.svelte";
	import SceneScan from "./SceneScan.svelte";
	import SceneStack from "./SceneStack.svelte";
	import SceneWorktrees from "./SceneWorktrees.svelte";
	import { m } from "#lib/i18n/m.ts";

	let {
		onfinish,
		onskip,
		atProjects = $bindable(false),
	}: {
		onfinish: () => void;
		onskip: () => void;
		/** The last slide (the project steps) is showing. */
		atProjects?: boolean;
	} = $props();

	interface Slide {
		/** Title and body are read when the slide is drawn (getters), so a language switch shows at once. */
		readonly title: string;
		readonly body: string;
		/** Two sky colours (top-left, bottom-right) behind the slide. */
		sky: [string, string];
		/** The docs page that explains the slide. */
		docs: string;
		scene?: Component;
	}
	const SLIDES: Slide[] = [
		{
			get title() {
				return m.onboarding_welcome_to_atlas();
			},
			get body() {
				return m.onboarding_deck_intro_body();
			},
			sky: ["#c9d2ff", "#f3c9e8"],
			docs: "introduction",
		},
		{
			get title() {
				return m.onboarding_deck_stack_title();
			},
			get body() {
				return m.onboarding_deck_stack_body();
			},
			sky: ["#bfe6d8", "#cfe3ff"],
			docs: "configuration",
			scene: SceneStack,
		},
		{
			get title() {
				return m.onboarding_deck_agents_title();
			},
			get body() {
				return m.onboarding_deck_agents_body();
			},
			sky: ["#ffe0b3", "#ffd0c2"],
			docs: "agents",
			scene: SceneAgents,
		},
		{
			get title() {
				return m.onboarding_deck_worktrees_title();
			},
			get body() {
				return m.onboarding_deck_worktrees_body();
			},
			sky: ["#c6dcff", "#d9ccff"],
			docs: "worktree-environments",
			scene: SceneWorktrees,
		},
	];
	const LAST = SLIDES.length; // the project steps

	// Mid-flow (a project is being added or its stack is starting) the deck resumes on the project steps, never on slide 1.
	let i = $state(w.phase === "welcome" && !w.adding ? 0 : LAST);
	let dir = $state(1);
	const go = (n: number) => {
		if (n < 0 || n > LAST) return;
		dir = n > i ? 1 : -1;
		i = n;
	};
	$effect(() => {
		atProjects = i === LAST;
	});
	const sky = $derived(i < LAST ? SLIDES[i]!.sky : (["#d6dcff", "#cfeee6"] as [string, string]));

	function onkeydown(e: KeyboardEvent) {
		if (i === LAST || e.metaKey || e.ctrlKey || e.altKey || e.defaultPrevented) return;
		if ((e.target as HTMLElement | null)?.closest("button, input, a")) return;
		if (e.key === "ArrowRight" || e.key === "Enter") go(i + 1);
		else if (e.key === "ArrowLeft") go(i - 1);
		else return;
		e.preventDefault();
	}
</script>

<svelte:window {onkeydown} />

<div class="deck" style:--a={sky[0]} style:--b={sky[1]} data-slide={i}>
	<div class="sky a" aria-hidden="true"></div>
	<div class="sky b" aria-hidden="true"></div>

	{#key i}
		<section class="slide" style:--dir={dir} aria-live="polite">
			{#if i < LAST}
				{@const s = SLIDES[i]!}
				<div class="visual" class:mark={!s.scene}>
					{#if s.scene}<s.scene />{:else}<Mark size={112} />{/if}
				</div>
				<h1>{s.title}</h1>
				<p class="lead">{s.body}</p>
				<a class="docs" href={docsPage(s.docs)} target="_blank" rel="noreferrer">{m.crew_onboarding_docs()}</a
				>
			{:else}
				<div class="phases" class:pinned={w.phase === "welcome"}>
					{#if w.phase === "welcome"}<SceneScan />{/if}
					<Phases {onfinish} />
				</div>
			{/if}
		</section>
	{/key}

	<!-- Outside the keyed slide and pinned from the bottom: the same button, in the same place, on every slide. -->
	{#if i < LAST}
		<div class="next">
			<Button size="lg" onclick={() => go(i + 1)}>
				{i === 0 ? m.onboarding_deck_get_started() : m.common_action_continue()}
				{#snippet trailing()}<ArrowRight size={15} />{/snippet}
			</Button>
		</div>
	{/if}
	<nav class="dots" aria-label={m.onboarding_deck_steps()}>
		{#each [...SLIDES, null] as _, k (k)}
			<button
				class:on={k === i}
				aria-label={m.onboarding_deck_step_of({ step: k + 1, total: LAST + 1 })}
				aria-current={k === i ? "step" : undefined}
				onclick={() => go(k)}
			></button>
		{/each}
	</nav>
	{#if i > 0 && w.phase === "welcome"}
		<button class="back" onclick={() => go(i - 1)} aria-label={m.common_action_back()}>
			<ArrowLeft size={15} />
		</button>
	{/if}
	{#if w.phase !== "up"}
		<button class="skip" data-testid={ACTIONS.skip} onclick={onskip}>
			{m.onboarding_hero_skip_for_now()}
		</button>
	{/if}
</div>

<style>
	.deck {
		/* Where the primary button of every slide starts; the content above it takes what is left. */
		--next-top: calc(100% - 122px);
		position: absolute;
		inset: 0;
		overflow: hidden;
		isolation: isolate;
		display: grid;
		justify-items: center;
		/* Follows the app's scheme (System by default, so the computer's light or dark): the kit tokens carry it. */
		background: var(--ca-surface-base);
		color: var(--ca-text-primary);
	}
	/* Two layers, each a soft blob pair; only their opacity and transform change between slides (compositor only). */
	.sky {
		position: absolute;
		inset: -20%;
		z-index: -1;
		pointer-events: none;
		transition:
			background 900ms ease,
			transform 1400ms cubic-bezier(0.2, 0.8, 0.2, 1);
	}
	:global(html.dark) .sky {
		opacity: 0.28;
		filter: saturate(1.6);
	}
	.sky.a {
		background: radial-gradient(45% 50% at 22% 20%, var(--a), transparent 70%);
	}
	.sky.b {
		background: radial-gradient(45% 55% at 82% 78%, var(--b), transparent 70%);
		animation: drift 18s ease-in-out infinite alternate;
	}
	@keyframes drift {
		to {
			transform: translate(-4%, -3%) scale(1.05);
		}
	}
	.slide {
		position: absolute;
		top: 0;
		bottom: 0;
		width: min(640px, calc(100% - 64px));
		display: flex;
		flex-direction: column;
		align-items: center;
		justify-content: safe center;
		padding-bottom: 130px;
		box-sizing: border-box;
		text-align: center;
		gap: 12px;
		/* `backwards`: a filled transform would leave the slide as the pinned button's containing block. */
		animation: enter 560ms cubic-bezier(0.2, 0.8, 0.2, 1) backwards;
	}
	@keyframes enter {
		from {
			opacity: 0;
			transform: translateX(calc(var(--dir) * 28px));
		}
	}
	/* One height for every slide's picture, smaller in a low window. */
	.visual {
		--visual: clamp(110px, 100vh - 350px, 296px);
		flex: none;
		width: min(100%, var(--visual) * 16 / 7.4);
		height: var(--visual);
		margin-bottom: 18px;
		animation: rise 700ms 80ms cubic-bezier(0.2, 0.8, 0.2, 1) both;
	}
	.visual.mark {
		display: grid;
		place-items: center;
	}
	@keyframes rise {
		from {
			opacity: 0;
			transform: translateY(14px) scale(0.98);
		}
	}
	.slide > h1,
	.slide > .lead {
		animation: rise 560ms cubic-bezier(0.2, 0.8, 0.2, 1) both;
	}
	.slide > h1 {
		animation-delay: 140ms;
	}
	.slide > .lead {
		animation-delay: 210ms;
	}
	h1 {
		margin: 0;
		font-size: 28px;
		line-height: 1.1;
		font-weight: 720;
		letter-spacing: -0.03em;
		text-wrap: balance;
	}
	.lead {
		margin: 0;
		max-width: 44ch;
		font-size: 14px;
		line-height: 1.5;
		color: var(--ca-text-secondary);
		text-wrap: pretty;
	}
	.docs {
		font-size: 12px;
		color: var(--ca-text-secondary);
	}
	.next {
		position: absolute;
		top: var(--next-top);
		left: 50%;
		translate: -50% 0;
		white-space: nowrap;
	}
	/* The project steps' first screen is where Continue leads: its primary button starts at the same height. */
	.phases.pinned :global(.actions) {
		position: absolute;
		top: var(--next-top);
		left: 0;
		right: 0;
		margin: 0;
		gap: 6px;
	}
	.phases {
		width: min(460px, 100%);
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 10px;
	}
	.dots {
		position: absolute;
		bottom: 26px;
		left: 50%;
		translate: -50% 0;
		display: flex;
		gap: 8px;
	}
	.dots button {
		width: 6px;
		height: 6px;
		padding: 0;
		border: 0;
		border-radius: 3px;
		background: color-mix(in oklab, var(--ca-text-primary) 22%, transparent);
		transition:
			width 300ms cubic-bezier(0.2, 0.8, 0.2, 1),
			background-color 300ms;
	}
	.dots button.on {
		width: 18px;
		background: var(--ca-text-primary);
	}
	.back,
	.skip {
		position: absolute;
		bottom: 18px;
		border: 0;
		background: none;
		font: inherit;
		font-size: 12px;
		color: var(--ca-text-secondary);
		padding: 6px 9px;
		border-radius: 8px;
	}
	.back {
		left: 20px;
		display: grid;
		place-items: center;
	}
	.skip {
		right: 20px;
	}
	.back:hover,
	.skip:hover {
		background: var(--ca-action-hover);
		color: var(--ca-text-primary);
	}
	@media (prefers-reduced-motion: reduce) {
		.slide,
		.slide > *,
		.visual,
		.sky.b {
			animation: none;
		}
	}
</style>
