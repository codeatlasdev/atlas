<script lang="ts">
	/**
	 * CrewDeck — the crew's strip above Settings, where the projects sidebar has its project icons: each crewmate's live
	 * face (the one its row and the chat draw) on a deck over a slowly swaying waterline, then "New crewmate". A name on
	 * hover, a click opens that chat. Up to `DECK_CAP` faces, then "+N".
	 */
	import { Tooltip } from "@codeatlasdev/ui";
	import CrewmateFace from "#lib/crew/CrewmateFace.svelte";
	import AddTile from "#lib/shell/side/AddTile.svelte";
	import { recruit } from "#lib/crew/workspace/actions.svelte.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { crewFace } from "#lib/crew/status/crewFace.ts";
	import { crewPresence } from "#lib/crew/status/crewPresence.ts";
	import { deckFaces } from "#lib/crew/workspace/deck.ts";
	import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
	import { useNow } from "#lib/clock.svelte.ts";
	import { m } from "#lib/i18n/m.ts";

	/** The "+N" opens ⌘K, where the crew that did not fit is found by name. */
	let { onmore }: { onmore: () => void } = $props();

	// While the recruit panel is open the tile stays on the tab order and says why it does nothing.
	const addLabel = $derived(
		recruit.creating
			? m.crew_workspace_sidebar_header_recruit_open()
			: m.crew_workspace_sidebar_header_new_crewmate(),
	);

	const FACE = 26;
	/** One wave is `PERIOD` px wide; the water is drawn two widths wide and slides one period, so the loop is seamless. */
	const WIDTH = 238;
	const PERIOD = 34;

	useNow(30_000);
	const standing = $derived(
		deckFaces(
			crew.activeCrewmates
				.map((e) => ({ ...e, live: crewPresence(e.hostKey, e.crewmate) }))
				.map((e) => ({
					...e,
					kind: e.live.presence.kind,
				})),
		),
	);

	/** A swell: `amp`-high waves of `PERIOD` px across `width`, closed below so it fills. */
	function swell(width: number, amp: number, phase = 0): string {
		const half = PERIOD / 2;
		let d = `M${-phase} 8`;
		for (let x = -phase, up = true; x < width; x += half, up = !up) {
			d += ` q${half / 2} ${up ? -amp : amp} ${half} 0`;
		}
		return `${d} V16 H${-phase} Z`;
	}
</script>

<div class="deck" role="group" aria-label={m.crew_workspace_deck_label()} style:--face="{FACE}px">
	<div class="line">
		<div class="crowd">
			{#each standing.shown as { hostKey, crewmate, live }, i (hostKey + "/" + crewmate.id)}
				{@const face = crewFace(hostKey, crewmate, live.presence)}
				<Tooltip content={crewmate.name} side="top" delay={250}>
					{#snippet triggerChild(props)}
						<button
							{...props}
							class="mate"
							style:--i={i}
							aria-label={m.crew_workspace_deck_open_chat({ name: crewmate.name })}
							onclick={() => void crewNav.openChat(hostKey, crewmate.id)}
						>
							<CrewmateFace
								seed={crewmate.id}
								look={crewmate.look}
								state={face.state}
								size={FACE}
								ack={face.ack}
								cheer={face.cheer}
							/>
						</button>
					{/snippet}
				</Tooltip>
			{/each}
			{#if standing.more > 0}
				<!-- Opens ⌘K: the crew that did not fit, by name. -->
				<button
					class="more"
					title={m.crew_workspace_deck_more({ count: standing.more })}
					aria-label={m.crew_workspace_deck_more({ count: standing.more })}
					onclick={onmore}
				>
					+{standing.more}
				</button>
			{/if}
		</div>
		<AddTile
			label={addLabel}
			aria-disabled={recruit.creating}
			onclick={() => {
				if (!recruit.creating) void recruit.start();
			}}
		/>
	</div>
	<!-- The deck is a plank; under it two swells of the brand colour slide past at different speeds. -->
	<svg class="water" viewBox="0 0 {WIDTH} 22" preserveAspectRatio="xMinYMin slice" aria-hidden="true">
		<rect class="plank" x="0" y="0" width={WIDTH} height="3" rx="1.5" />
		<g class="swell back"><path d={swell(WIDTH + PERIOD * 2, 3, PERIOD)} transform="translate(0 4)" /></g>
		<g class="swell front"><path d={swell(WIDTH + PERIOD * 2, 2.5, PERIOD)} transform="translate(0 7)" /></g>
	</svg>
</div>

<style>
	.deck {
		display: flex;
		flex-direction: column;
	}
	.line {
		display: flex;
		align-items: flex-end;
		justify-content: space-between;
	}
	.crowd {
		min-width: 0;
		flex-wrap: wrap;
		display: flex;
		align-items: flex-end;
		/* The globe is drawn inset in its box: pull the first box out so the drawing sits on the gutter. */
		margin-left: calc(var(--face) * var(--face-pad) * -1);
		/* They stand on the plank: the drawing ends a hair above the box's floor. */
		margin-bottom: -2px;
		position: relative;
		z-index: 1;
	}
	.mate {
		flex: none;
		width: var(--face);
		height: var(--face);
		padding: 0;
		border: none;
		border-radius: 8px;
		background: none;
		cursor: default;
		transition: transform 150ms;
		animation: bob 5.5s ease-in-out infinite alternate;
		animation-delay: calc(var(--i) * -0.9s);
	}
	.mate:hover {
		transform: translateY(-2px);
	}
	.mate:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.more {
		align-self: center;
		margin-left: 4px;
		padding: 2px 4px;
		border: none;
		border-radius: 6px;
		background: none;
		font: inherit;
		font-size: 11px;
		font-weight: 600;
		color: var(--ca-text-secondary);
		cursor: default;
	}
	.more:hover {
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}
	.more:focus-visible {
		outline: 2px solid var(--ca-brand-main);
		outline-offset: 1px;
	}
	.water {
		display: block;
		width: 100%;
		height: 16px;
		overflow: hidden;
		color: var(--ca-brand-main);
	}
	.plank {
		fill: var(--ca-text-disabled);
		opacity: 0.55;
	}
	.swell path {
		fill: currentColor;
	}
	.swell.back {
		opacity: 0.16;
		animation: drift 14s linear infinite;
	}
	.swell.front {
		opacity: 0.26;
		animation: drift 9s linear infinite reverse;
	}
	@keyframes drift {
		to {
			transform: translateX(-34px);
		}
	}
	/* The deck rocks a touch: each crewmate a little out of step with the next. */
	@keyframes bob {
		from {
			transform: translateY(0);
		}
		to {
			transform: translateY(-1.5px);
		}
	}
	@media (prefers-reduced-motion: reduce) {
		.mate,
		.swell {
			animation: none;
		}
		.mate:hover {
			transform: none;
		}
	}
</style>
