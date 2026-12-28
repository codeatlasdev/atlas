<script lang="ts">
	/**
	 * HeroFavorite — the first mate: the first row of the list, marked with a star, with two lines of what it says. Its
	 * live face (the same one its row and the chat draw), name, the step it is on or its last line, and its presence.
	 * It fidgets now and then (one gesture every 5-11 s, never while it works), paused while the window is hidden. It
	 * has the crewmate's one menu, like a row (the "…" on hover and focus, a right-click).
	 */
	import { Star } from "@lucide/svelte";
	import { ContextMenu } from "@codeatlasdev/ui";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import type { Entry } from "#lib/crew/sidebar.ts";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import { crewFace } from "#lib/crew/status/crewFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import PresenceChip from "#lib/crew/status/PresenceChip.svelte";
	import CrewmateMenuItems from "#lib/crew/workspace/CrewmateMenuItems.svelte";
	import CrewmateMore from "#lib/crew/workspace/CrewmateMore.svelte";
	import { plainText } from "#lib/plainText.ts";
	import { useNow } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";
	import "#lib/shell/side/side.css";

	let { hero, active, onselect }: { hero: Entry; active: boolean; onselect: () => void } = $props();

	const FACE = 32;
	const GESTURES = ["hop", "tilt", "wiggle"] as const;
	let gesture = $state<(typeof GESTURES)[number] | "">("");
	$effect(() => {
		let t: ReturnType<typeof setTimeout>;
		const next = () => {
			t = setTimeout(
				() => {
					if (!document.hidden && presence.kind !== "working") {
						gesture = GESTURES[Math.floor(Math.random() * GESTURES.length)];
						setTimeout(() => (gesture = ""), 1000);
					}
					next();
				},
				5000 + Math.random() * 6000,
			);
		};
		next();
		return () => clearTimeout(t);
	});

	useNow(30_000);
	const live = $derived(crewPresence(hero.hostKey, hero.crewmate));
	const presence = $derived(live.presence);
	const face = $derived(crewFace(hero.hostKey, hero.crewmate, presence));
	const working = $derived(presence.kind === "working");
	/** What it is on right now, else the last thing it said, else what it is for. */
	const line = $derived(
		working
			? (live.step ?? m.crew_workspace_status_working())
			: (hero.crewmate.last?.text && plainText(hero.crewmate.last.text)) || hero.crewmate.role || "",
	);
</script>

<ContextMenu focusable={false}>
	{#snippet menu()}<CrewmateMenuItems hostKey={hero.hostKey} crewmate={hero.crewmate} />{/snippet}
	<div class="hero-wrap">
		<button
			class="hero-btn side-row"
			data-on={active || undefined}
			class:active
			onclick={onselect}
			aria-label={m.crew_workspace_hero_favorite_label({ name: hero.crewmate.name })}
			aria-current={active ? "page" : undefined}
		>
			<!-- Every few seconds the first mate does one small gesture, so it reads as alive at a glance. -->
			<span class="hero-face" data-gesture={gesture} style:--face={`${FACE}px`}>
				<CrewmateFace
					seed={hero.crewmate.id}
					look={hero.crewmate.look}
					state={face.state}
					size={FACE}
					ack={face.ack}
					cheer={face.cheer}
				/>
				{#if crew.hasUnread(hero.hostKey, hero.crewmate.id)}
					<span class="hero-unread" aria-label={m.crew_workspace_crewmate_list_row_unread_messages()}></span>
				{/if}
			</span>
			<span class="hero-body">
				<span class="hero-top">
					<span class="hero-name">{hero.crewmate.name}</span>
					<Star class="hero-mark" size={12} aria-hidden="true" />
					<span class="hero-chip"><PresenceChip {presence} /></span>
				</span>
				<span class="hero-line" class:crew-shimmer={working}>{line}</span>
			</span>
		</button>
		<div class="hero-more">
			<CrewmateMore hostKey={hero.hostKey} crewmate={hero.crewmate} shortcut={active} />
		</div>
	</div>
</ContextMenu>

<style>
	.hero-wrap {
		position: relative;
		flex: none;
		margin: 0 var(--side-hit) 1px;
	}
	.hero-btn {
		display: flex;
		align-items: center;
		gap: 10px;
		width: 100%;
		text-align: left;
		padding: 8px calc(var(--side-gutter) - var(--side-hit));
		background: none;
		border: none;
		cursor: default;
	}
	/* The globe is drawn inset in its box: pull the box out so the drawing, not the box, sits on the gutter. */
	.hero-face {
		position: relative;
		flex: none;
		width: var(--face);
		height: var(--face);
		margin-left: calc(var(--face) * var(--face-pad) * -1);
		transform-origin: 50% 100%;
	}
	.hero-face[data-gesture="hop"] {
		animation: hero-hop 700ms cubic-bezier(0.3, 0, 0.3, 1);
	}
	.hero-face[data-gesture="tilt"] {
		animation: hero-tilt 900ms ease-in-out;
	}
	.hero-face[data-gesture="wiggle"] {
		animation: hero-wiggle 800ms ease-in-out;
	}
	@keyframes hero-hop {
		0%,
		100% {
			transform: none;
		}
		20% {
			transform: scale(1.08, 0.9);
		}
		50% {
			transform: translateY(-9px) scale(0.95, 1.06);
		}
		80% {
			transform: scale(1.05, 0.95);
		}
	}
	@keyframes hero-tilt {
		0%,
		100% {
			transform: none;
		}
		35%,
		65% {
			transform: rotate(-12deg);
		}
	}
	@keyframes hero-wiggle {
		0%,
		100% {
			transform: none;
		}
		20% {
			transform: rotate(9deg);
		}
		45% {
			transform: rotate(-8deg);
		}
		70% {
			transform: rotate(4deg);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.hero-face {
			animation: none !important;
		}
	}
	.hero-body {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		gap: 2px;
	}
	.hero-top {
		display: flex;
		align-items: center;
		gap: 5px;
		min-width: 0;
	}
	.hero-name {
		flex: 0 1 auto;
		min-width: 0;
		font-size: 13px;
		font-weight: 600;
		color: var(--ca-text-primary);
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.hero-top :global(.hero-mark) {
		flex: none;
		/* The star sat 0.75px above the middle of the name's capitals. */
		translate: 0 0.5px;
		color: var(--ca-semantic-warning);
		fill: currentColor;
	}
	/* The chip is for what is not calm; on hover and focus the "…" takes its place. */
	.hero-chip {
		margin-left: auto;
		min-width: 0;
		display: flex;
	}
	.hero-line {
		font-size: 12px;
		line-height: 1.35;
		color: var(--ca-text-secondary);
		display: -webkit-box;
		-webkit-line-clamp: 2;
		line-clamp: 2;
		-webkit-box-orient: vertical;
		overflow: hidden;
		overflow-wrap: anywhere;
	}
	/* The "…" is in the tab order always; it shows on hover, on keyboard focus and while its menu is open. */
	.hero-more {
		position: absolute;
		top: 8px;
		/* Its dots end on the right gutter (the button is 24px wide, the dots 14px). */
		right: calc(var(--side-gutter) - var(--side-hit) - 5px);
		opacity: 0;
	}
	.hero-wrap:hover .hero-more,
	.hero-wrap:has(:focus-visible) .hero-more,
	.hero-more:has(:global([aria-expanded="true"])) {
		opacity: 1;
	}
	.hero-wrap:hover .hero-chip,
	.hero-wrap:has(:focus-visible) .hero-chip,
	.hero-wrap:has(:global([aria-expanded="true"])) .hero-chip {
		visibility: hidden;
	}
	@media (hover: none) {
		.hero-more {
			opacity: 1;
		}
		.hero-chip {
			visibility: hidden;
		}
	}
	.hero-unread {
		position: absolute;
		top: 4px;
		left: calc(var(--face) * var(--face-pad));
		width: 10px;
		height: 10px;
		border-radius: 50%;
		background: var(--ca-brand-main);
		border: 2px solid var(--ca-surface-sunken);
		pointer-events: none;
	}
</style>
