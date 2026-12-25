<script lang="ts">
	/**
	 * CrewViewBar — top-edge hover switcher for the Crew workspace, a shortcut to the always-visible `ViewSwitcher`
	 * (the view headers and the sidebar). Pattern mirrors WorkspaceRail: a thin hot-zone at the top edge reveals the
	 * segmented control after SHOW_DELAY_MS.
	 *
	 * Centred on the pane beside col-left (270 px), at the height of the other views' header (`--crew-head-centre`,
	 * ViewHeader): the switcher is at the same spot in Chat as in Board, Needs you and Organization, and never over the
	 * macOS traffic-light area or the left column's drag region.
	 */
	import ViewSwitcher from "#lib/crew/ViewSwitcher.svelte";
	import { SHOW_DELAY_MS, HIDE_DELAY_MS } from "#lib/shell/workspaceRail.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { reducedMotion } from "#lib/crew/motion.ts";
	import { expireHint, hintPending, markHintSeen } from "#lib/shell/edgeHint.ts";
	import { m } from "#lib/i18n/m.ts";

	let visible = $state(false);
	let hideTimer: ReturnType<typeof setTimeout> | undefined;
	let showTimer: ReturnType<typeof setTimeout> | undefined;

	const shortcut = $derived(shortcutFor("atlas::ToggleCrewBoard") ?? "");

	const HINT_KEY = "atlas.crewViewBarHintSeen";
	let hint = $state(typeof localStorage !== "undefined" && hintPending(localStorage, HINT_KEY));

	/**
	 * Watch the pointer instead of a hover strip. The strip was 6 px at the very top, which on macOS is the window's
	 * resize edge: the system takes the mouse there and the page never saw `mouseenter`, so the bar never opened. A
	 * listener on the window also blocks no clicks (the chat header sits right below).
	 */
	const EDGE_PX = 16;
	/** Left of this is the traffic lights and the crewmate list's drag area. */
	const LEFT_CLEAR_PX = 80;
	let near = $state(false);
	function onPointerMove(e: PointerEvent) {
		const atEdge = e.clientY <= EDGE_PX && e.clientX >= LEFT_CLEAR_PX;
		if (atEdge === near) return;
		near = atEdge;
		if (atEdge) onHotZoneEnter();
		// Leaving the edge starts the hide, unless the pointer went onto the bar (its mouseenter already ran: the
		// browser fires it before this window pointermove, so it cannot cancel a hide started here).
		else if (!overBar) onBarLeave();
	}

	function onHotZoneEnter() {
		clearTimeout(hideTimer);
		showTimer = setTimeout(() => {
			visible = true;
		}, SHOW_DELAY_MS);
	}

	let overBar = false;
	function onBarLeave() {
		overBar = false;
		clearTimeout(showTimer);
		hideTimer = setTimeout(() => {
			visible = false;
		}, HIDE_DELAY_MS);
	}

	function onBarEnter() {
		overBar = true;
		clearTimeout(hideTimer);
	}

	$effect(() => {
		if (!hint) return;
		if (visible) {
			hint = false;
			markHintSeen(localStorage, HINT_KEY);
			return;
		}
		return expireHint(localStorage, HINT_KEY, () => (hint = false));
	});
</script>

<svelte:window onpointermove={onPointerMove} />

<!-- Always-visible horizontal handle: anchors the discoverable affordance -->
<div class="crew-edge-handle edge-handle" class:near class:hidden={visible} aria-hidden="true"></div>

{#if hint && !visible}
	<button
		class="crew-edge-hint edge-hint"
		data-native-cover="cut"
		onmouseenter={onHotZoneEnter}
		onclick={() => (visible = true)}
	>
		{m.crew_workspace_view_bar_board()} <span class="kbd">{shortcut}</span>
	</button>
{/if}

<!-- Segmented control: slides down from the top on hover. Out of sight it is inert, so Tab never lands on it. -->
<div
	class="bar"
	class:visible
	class:reduced={reducedMotion}
	data-native-cover={visible ? "cut" : undefined}
	role="toolbar"
	tabindex="-1"
	inert={!visible}
	aria-label={m.crew_workspace_view_bar_crew_view_switcher()}
	onmouseenter={onBarEnter}
	onmouseleave={onBarLeave}
>
	<ViewSwitcher onpick={() => (visible = false)} />
</div>

<style>
	/* Always-visible horizontal pill at the top center — makes the switcher findable. Below the resize edge. */
	/* ONE centre for the view switcher on every view: the middle of the pane beside the crewmate list. The Board hides
	   the list but keeps this x (ViewHeader pads its left by the list's width), so the switcher never moves between
	   views. --crew-sidebar-w is the list's width (CrewSidebar) and ViewHeader's offset. */
	:global(:root) {
		--crew-sidebar-w: 270px;
		--crew-center: calc(50% + var(--crew-sidebar-w) / 2);
	}
	.edge-handle {
		left: var(--crew-center);
		top: 6px;
		translate: -50% 0;
		width: 28px;
		height: 3px;
		opacity: 0.3;
		z-index: 1702;
		transition:
			opacity 150ms ease,
			width 150ms ease;
	}

	.edge-handle.near {
		opacity: 0.8;
		width: 40px;
	}

	.edge-handle.hidden {
		opacity: 0;
	}

	/* First-run hint label */
	.edge-hint {
		--crew-hint-from: translateY(-5px);
		--crew-kbd-opacity: 0.65;
		left: var(--crew-center);
		top: 10px;
		translate: -50% 0;
		z-index: 1702;
		padding: 4px 10px;
	}

	/* Segmented control: slides down from above the top edge onto the header's centre line, where ViewHeader holds the
	   same switcher in the other views. The pill has no padding of its own, so the switcher lands exactly there. */
	.bar {
		position: fixed;
		left: var(--crew-center);
		top: var(--crew-head-centre);
		translate: -50% calc(-50% - var(--crew-head-centre) - 48px);
		z-index: 1701;
		display: flex;
		border-radius: 8px;
		background: var(--ca-surface-overlay, var(--ca-surface-base));
		box-shadow: var(--ca-shadow-md, var(--ca-shadow-sm));
		transition: translate 180ms ease-out;
	}

	.bar.visible {
		translate: -50% -50%;
	}

	.bar.reduced {
		transition: none;
	}
</style>
