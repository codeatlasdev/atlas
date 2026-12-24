<script lang="ts">
	import type { Snippet } from "svelte";
	import { peek } from "#lib/stores/docks.svelte.ts";
	import { onModalChange } from "#lib/modalOpen.ts";
	import { pushZones } from "#lib/shell/nativeSwipe.ts";
	import {
		CLOSE_DELAY,
		inHotZone,
		openDelay,
		peekAction,
		regionOf,
		sameRegion,
		type PeekAction,
		type PeekRegion,
	} from "#lib/shell/peek.ts";

	/**
	 * Arc-style peek for a hidden sidebar. The panel is always mounted and pre-rendered; showing
	 * it only flips a transform (compositor-only: no layout, no mount, and the backdrop blur
	 * layer is static, it is translated, never re-rasterized).
	 *
	 * The pointer handler is O(1) and allocation-free: it runs in a rAF-coalesced tick, keeps the
	 * hot-zone state in plain variables and touches reactive state only when the pointer crosses
	 * a region boundary (enter / leave), never per move.
	 *
	 * `active` is true while the sidebar is hidden (the peek is armed); `size` is the panel width. `pinned` shows the
	 * same panel, with the same content, as the column beside the page (the left sidebar mounts once, here).
	 */
	let {
		edge,
		size,
		label,
		active = true,
		pinned = false,
		accent,
		children,
	}: {
		edge: "left" | "right";
		size: number;
		label: string;
		active?: boolean;
		pinned?: boolean;
		/** The panel glass is tinted with it; it is set on the glass, never inherited (#452). */
		accent?: string;
		children: Snippet;
	} = $props();

	let panel: HTMLElement | undefined;
	let timer = 0;
	let raf = 0;
	// Plain (non-reactive) hot-path state.
	let mx = 0;
	let lastX = 0;
	let lastT = 0;
	let speed = 0;
	const NO_REGION: PeekRegion = { hot: false, over: false };
	let region: PeekRegion = NO_REGION;
	let open = false;
	// A modal layer (Dialog, Sheet, Settings, the palette) is up: the page behind it is inert, so a panel sliding in
	// under it is dead weight and looks broken. Fed by the kit's `layerchange` (modalOpen.ts), never a per-dialog flag.
	let modal = false;

	const clear = () => (clearTimeout(timer), (timer = 0));

	/** What the panel is on screen. */
	function paint() {
		if (!panel) return;
		panel.classList.toggle("shown", open);
		panel.classList.toggle("pinned", pinned);
		panel.toggleAttribute("inert", !open && !pinned);
		panel.setAttribute("aria-hidden", String(!open && !pinned));
		// Native views (browser, terminal) sit below the page: the peek is ordinary DOM above them, and this flip is how the hit map (`native/hit.ts`) learns the panel now owns the pointer. Pinned, it covers none of them.
		panel.dataset.state = pinned ? "pinned" : open ? "open" : "closed";
	}

	/** The single write that crosses into reactivity and the DOM. */
	function set(on: boolean) {
		if (on && (modal || pinned)) return;
		if (open === on) return;
		open = on;
		peek[edge] = on;
		paint();
		// The sidebar inside this panel is a swipe zone only while the panel is open (`rectOf` skips `[inert]`), and a
		// transform flip fires no resize: tell the engine now (inert flipped) and again once the slide has settled
		// (`ontransitionend`, below), when the panel is at its resting rect. Trailing, once per open/close, never per move.
		pushZones(true);
	}

	/** Grace-delayed close; a menu or dialog opened from the panel lives in a portal, so wait for it. */
	function closeSoon() {
		if (document.querySelector("[role=menu], [role=dialog], [role=listbox]")) {
			timer = window.setTimeout(closeSoon, CLOSE_DELAY);
			return;
		}
		set(false);
	}

	function act(a: PeekAction) {
		if (a.do === "none") return;
		clear();
		if (a.do === "schedule-open") timer = window.setTimeout(() => set(true), openDelay(edge));
		else if (a.do === "open-now") set(true);
		else if (a.do === "schedule-close") timer = window.setTimeout(closeSoon, CLOSE_DELAY);
		else if (a.do === "close-now") set(false);
	}

	/** Runs at most once per frame, with the latest pointer position. */
	function tick() {
		raf = 0;
		const w = window.innerWidth;
		const next = regionOf(edge, mx, w, size, open);
		if (sameRegion(next, region)) return; // same region: nothing to decide, nothing to write
		region = next;
		// Speed toward the edge, px/ms (left edge: moving left is approaching).
		// Only the left edge opens on a flick (peek.ts).
		const toward = edge === "left" ? -speed : 0;
		act(peekAction({ open }, { t: "move", hot: next.hot, over: next.over, speed: toward }));
	}

	function onmove(e: PointerEvent) {
		if (e.buttons) return; // dragging something (a split, a selection): never pop a panel
		const now = e.timeStamp;
		const dt = now - lastT;
		if (dt > 0) speed = speed * 0.5 + ((e.clientX - lastX) / dt) * 0.5;
		lastX = mx = e.clientX;
		lastT = now;
		if (!raf) raf = requestAnimationFrame(tick);
	}

	/** A press (a selection or a drag starts, a click lands): a dwell in progress is over, and the next move decides anew. */
	function onpress() {
		if (open) return;
		clear();
		region = NO_REGION;
	}

	$effect(() => {
		if (!active) return;
		window.addEventListener("pointermove", onmove, { passive: true });
		window.addEventListener("pointerdown", onpress, { capture: true, passive: true });
		const leave = () =>
			act(peekAction({ open }, { t: "leave-window", atEdge: inHotZone(edge, mx, window.innerWidth) }));
		document.documentElement.addEventListener("pointerleave", leave);
		return () => {
			window.removeEventListener("pointermove", onmove);
			window.removeEventListener("pointerdown", onpress, { capture: true });
			document.documentElement.removeEventListener("pointerleave", leave);
			cancelAnimationFrame(raf);
			raf = 0;
			clear();
			region = NO_REGION;
			set(false);
		};
	});

	$effect(() =>
		onModalChange((on) => {
			if (on === modal) return;
			modal = on;
			if (!on) return;
			clear(); // a dwell that started before the dialog opened must not fire behind it
			region = NO_REGION; // and the pointer still at the edge must start a new one when the dialog is gone
			set(false);
		}),
	);

	// Pinning or hiding changes what the panel is without opening or closing it.
	$effect(() => {
		void pinned;
		paint();
		pushZones(true);
	});

	// Something else dropped the peek (toggleDock / toggleSidebar): resync the plain flag and the DOM.
	$effect(() => {
		if (!peek[edge] && open) set(false);
	});

	// Escape dismisses a peek, as it does any transient surface.
	function onkeydown(e: KeyboardEvent) {
		if (e.key === "Escape" && open) act(peekAction({ open: true }, { t: "force-close" }));
	}
</script>

<svelte:window {onkeydown} />

{#if active}<div class="edge-zone {edge}" aria-hidden="true"></div>{/if}
<div
	bind:this={panel}
	class="peek-panel {edge}"
	class:pinned
	style:--sidebar-w="{size}px"
	role="complementary"
	aria-label={label}
	aria-hidden="true"
	inert
	ontransitionend={(e) => e.target === e.currentTarget && e.propertyName === "transform" && pushZones(true)}
>
	<div class="peek-glass" aria-hidden="true" style:--space-accent={accent}></div>
	<div class="peek-body">
		{#if active || pinned}{@render children()}{/if}
	</div>
</div>
