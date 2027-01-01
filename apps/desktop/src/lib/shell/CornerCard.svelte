<script lang="ts">
	/**
	 * The one card shell of the bottom-right corner: a claim in the coordinator while mounted, drawn only when the
	 * plan says so (a suggestion that waits, a toast folded into "+N more" render nothing), moved into the corner
	 * column of its layer, placed by its slot, same width, radius and elevation as every other card. Esc inside it calls
	 * `ondismiss`; hovering or focusing it, or a modal covering it, calls `onpause` (and `onresume` after), so a timer
	 * never runs out under the pointer or behind a dialog.
	 */
	import { onDestroy, untrack, type Snippet } from "svelte";
	import { corner as inCorner } from "./cornerStack.ts";
	import { corner, type Layer } from "./corner.svelte.ts";
	import { cornerFlow } from "./cornerMotion.ts";
	import type { CardKind } from "./cornerPlan.ts";

	interface Props {
		id: string;
		kind: CardKind;
		/** False for a card that is not a claim but takes a place in the plan itself (the "+N more" row). */
		claim?: boolean;
		role?: "alert" | "status" | "group" | "complementary";
		/** Accessible name; every card has one. */
		label: string;
		ondismiss?: () => void;
		onpause?: () => void;
		onresume?: () => void;
		/** What it says; when it changes the card counts as born now, in the layer on top. */
		rev?: unknown;
		/** The layer of a card that is not a claim. */
		of?: Layer;
		children: Snippet;
	}

	let {
		id,
		kind,
		claim = true,
		role,
		label,
		ondismiss,
		onpause,
		onresume,
		rev,
		of = null,
		children,
	}: Props = $props();

	// A card that moves on to another id gives its place back and takes one for the new one. The claim itself reads the
	// claim list: untracked, or the effect would re-run on every change it makes.
	// Derived, so a parent that re-renders with the same id does not claim again (that would be a birth in a new layer).
	let name = $derived(id);
	let as = $derived(kind);
	$effect(() => {
		if (!claim) return;
		const [of, type] = [name, as];
		return untrack(() => corner.claim(of, type));
	});

	let told = untrack(() => rev);
	$effect(() => {
		if (rev === told) return;
		told = rev;
		untrack(() => corner.bump(id));
	});

	let layer = $derived(claim ? corner.layerOf(id) : of);
	let slot = $derived(corner.slot(id, layer));
	/** A modal opened over it: out of reach, and its time does not run. */
	let covered = $derived(layer !== corner.modal);

	/** How far behind the whole toast it is; 0: it is whole. */
	let depth = $derived(corner.planOf(layer).behind[id] ?? 0);
	/** It shares the deck: its time stops with the others', also while the pointer is on one of them. */
	let deck = $derived(kind === "toast" && corner.planOf(layer).toasts.length > 1);

	let hovered = false;
	let focused = false;
	function hold() {
		const on = !covered && (hovered || focused);
		if (kind === "toast") corner.reach(id, on);
		if (covered || on || (deck && corner.deckOpen)) onpause?.();
		else onresume?.();
	}
	// A toast that goes while the pointer is on it gets no `mouseleave`.
	onDestroy(() => corner.reach(id, false));
	// The deck opens and closes for every toast in it, not only for the one under the pointer.
	let open = untrack(() => corner.deckOpen);
	$effect(() => {
		if (corner.deckOpen === open) return;
		open = corner.deckOpen;
		if (kind === "toast") untrack(hold);
	});

	let wasCovered = false;
	$effect(() => {
		const now = covered;
		untrack(() => {
			// No `mouseleave` or `focusout` can be trusted across a dialog opening under the pointer.
			if (now) ((hovered = focused = false), onpause?.());
			else if (wasCovered) onresume?.();
			wasCovered = now;
		});
	});

	// A card folded away under the pointer gets no `mouseleave`: its time must not stay held.
	$effect(() => {
		if (slot >= 0 || !(hovered || focused)) return;
		hovered = focused = false;
		untrack(hold);
	});

	function onkeydown(e: KeyboardEvent) {
		if (e.key !== "Escape" || !ondismiss) return;
		e.stopPropagation();
		ondismiss();
	}
</script>

{#if slot >= 0}
	<div
		use:inCorner={layer}
		class="slot"
		class:behind={depth > 0}
		data-corner-card={id}
		style:order={slot}
		style:--depth={depth}
		style:z-index={depth ? -depth : undefined}
	>
		<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
		<div
			class="card"
			data-native-cover="cut"
			{role}
			aria-label={label}
			data-kind={kind}
			in:cornerFlow|global
			out:cornerFlow|global={{ out: true }}
			{onkeydown}
			onmouseenter={() => ((hovered = true), hold())}
			onmouseleave={() => ((hovered = false), hold())}
			onfocusin={() => ((focused = true), hold())}
			onfocusout={(e) => ((focused = e.currentTarget.contains(e.relatedTarget as Node | null)), hold())}
		>
			{@render children()}
		</div>
	</div>
{/if}

<style>
	/* A card takes the size of what it says; their right edges line up. */
	.slot {
		display: flex;
		justify-content: flex-end;
		width: 100%;
	}
	.card {
		width: fit-content;
		min-width: 220px;
		max-width: 100%;
		box-sizing: border-box;
		border-radius: var(--ca-radius-lg, 14px);
		color: var(--ca-text-primary);
		/* Opaque: it floats over the pager, and a blur over moving content re-renders every frame of a swipe. */
		background: var(--ca-surface-raised);
		box-shadow:
			0 0 0 0.5px var(--ca-outline-subtle),
			var(--ca-shadow-md);
	}
	/* Behind the whole toast: an edge of it shows, a little narrower for each step back. The card keeps the height of the
	   lowest one, so nothing of it comes out under the one in front. */
	.behind {
		justify-content: center;
		align-items: flex-start;
		height: 7px;
		margin-bottom: calc(-1 * var(--corner-gap, 8px));
	}
	.behind > .card {
		width: calc(100% - var(--depth) * 20px);
		max-width: none;
		height: 44px;
		overflow: hidden;
	}
	.behind > .card > :global(*) {
		opacity: 0;
	}
	/* A deck is as wide as the column, so the cards in it line up. */
	:global(.corner-column:has(> .behind)) .card[data-kind="toast"]:not(.behind > *) {
		width: 100%;
	}
	/* The list and the "+N more" row keep the column's width, and so does every card of a narrow window's sheet. */
	.card[data-kind="checklist"] {
		width: 100%;
	}
	@media (max-width: 520px) {
		.card {
			width: 100%;
		}
	}
	/* Only what needs you now carries a colour: a tinted hairline, the same on every card. */
	.card[data-kind="alert"] {
		box-shadow:
			0 0 0 0.5px color-mix(in oklab, var(--ca-semantic-error) 45%, var(--ca-outline-subtle)),
			var(--ca-shadow-md);
	}
	/* A warning's hairline is the warning's colour, not the error's. */
	.card[data-kind="alert"]:has(:global([data-tone="warning"])) {
		box-shadow:
			0 0 0 0.5px color-mix(in oklab, var(--ca-semantic-warning) 45%, var(--ca-outline-subtle)),
			var(--ca-shadow-md);
	}
</style>
