<script lang="ts">
	import { ws } from "#lib/stores/workspace.svelte.ts";
	import { docks } from "#lib/stores/docks.svelte.ts";
	import { shortcutFor } from "#lib/keymap.svelte.ts";
	import { SHOW_DELAY_MS, HIDE_DELAY_MS } from "./workspaceRail.ts";
	import { expireHint, hintPending, markHintSeen } from "./edgeHint.ts";
	import { crew } from "#lib/stores/crew.svelte.ts";
	import { CodeXml } from "@lucide/svelte";
	import CrewFlag from "#lib/crew/CrewFlag.svelte";
	import { reducedMotion } from "#lib/crew/motion.ts";
	import "#lib/crew/crew.css";
	import { m } from "#lib/i18n/m.ts";

	// visible = rail is shown; everything else in the window slides right by RAIL_W to make room
	let visible = $state(false);
	// pinned = keep expanded while tooltip/menu is open
	let pinned = $state(false);
	let hideTimer: ReturnType<typeof setTimeout> | undefined;
	let showTimer: ReturnType<typeof setTimeout> | undefined;
	let railEl: HTMLElement | undefined;

	const RAIL_W = 72;
	const SLIDE_MS = 180;

	const shortcut = $derived(shortcutFor("atlas::ToggleCrewWorkspace"));
	const titled = (plain: string, keyed: (v: { shortcut: string }) => string) =>
		shortcut ? keyed({ shortcut }) : plain;
	const needsYouCount = $derived(crew.needsYouCount);
	/** A hidden sidebar owns the left edge (its peek): two panels there made the peek and then the whole window move. */
	const armed = $derived(docks.sidebar || ws.appMode !== "ide");

	// "Push everything aside" without reflowing: animating a width relays out the sidebar, the page and every
	// terminal on each frame, which stuttered. The siblings slide by `translate` on the compositor instead.
	// Native terminals can't follow a CSS transform, and parking them for the slide blinked: they are told
	// (`atlas:rail-slide`) and play the same slide on their own layer (`term_slide`). Other native views
	// (browser tabs) re-sync once at the end (a `resize` makes every `watchSlot` measure again).
	let running: Animation[] = [];
	let first = true;
	$effect(() => {
		const on = visible;
		const app = railEl?.parentElement;
		if (!app) return;
		if (first) {
			first = false;
			return;
		}
		const kids = [...app.children].filter(
			(k): k is HTMLElement => k instanceof HTMLElement && k !== railEl && !k.classList.contains("hot-zone"),
		);
		const from = kids.map((k) => getComputedStyle(k).translate);
		const ms = reducedMotion ? 0 : SLIDE_MS;
		for (const a of running) a.cancel();
		const to = on ? `${RAIL_W}px 0` : "0px 0";
		window.dispatchEvent(new CustomEvent("atlas:rail-slide", { detail: { dx: on ? RAIL_W : -RAIL_W, ms } }));
		running = kids.map((k, i) =>
			k.animate([{ translate: from[i] === "none" ? "0px 0" : from[i] }, { translate: to }], {
				duration: ms,
				easing: "ease-out",
				fill: "forwards",
			}),
		);
		const mine = running;
		void Promise.all(mine.map((a) => a.finished))
			.then(() => {
				if (running !== mine) return;
				if (!on) for (const a of mine) a.cancel();
				window.dispatchEvent(new Event("resize"));
			})
			.catch(() => {});
	});

	function onHotZoneEnter() {
		if (!armed) return;
		clearTimeout(hideTimer);
		showTimer = setTimeout(() => {
			visible = true;
		}, SHOW_DELAY_MS);
	}

	function onRailLeave() {
		clearTimeout(showTimer);
		if (pinned) return;
		hideTimer = setTimeout(() => {
			visible = false;
		}, HIDE_DELAY_MS);
	}

	function onRailEnter() {
		clearTimeout(hideTimer);
	}

	function setMode(mode: "ide" | "crew") {
		ws.appMode = mode;
		visible = false;
		pinned = false;
	}

	// The rail is hidden until the pointer reaches the edge, so it must announce itself: a small handle always
	// peeks at the left edge, and the first time, a hint says what it is: gone for good once the rail opens or
	// after a few seconds, so it never sits over the sidebar for a user who does not go looking for the rail.
	const HINT_KEY = "atlas.railHintSeen";
	let hint = $state(hintPending(localStorage, HINT_KEY));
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

<!-- Hot-zone: thin fixed strip at left edge, only active when rail is hidden -->
<div
	class="hot-zone"
	class:inactive={visible || !armed}
	data-native-cover={visible || !armed ? undefined : "cut"}
	aria-hidden="true"
	onmouseenter={onHotZoneEnter}
	onmouseleave={onRailLeave}
></div>

<!-- Always-visible handle: tells the user something lives at this edge. -->
<div
	class="crew-edge-handle edge-handle"
	class:hidden={visible}
	class:alert={needsYouCount > 0}
	aria-hidden="true"
></div>
{#if hint && !visible}
	<button
		class="crew-edge-hint edge-hint"
		data-native-cover="cut"
		onclick={() => (visible = true)}
		onmouseenter={onHotZoneEnter}
	>
		{m.shell_chrome_workspace_rail_workspaces()}
		{#if shortcut}<span class="kbd">{shortcut}</span>{/if}
	</button>
{/if}

<!-- Rail: a fixed column that slides in; the rest of the window slides aside by the same width -->
<div
	bind:this={railEl}
	class="rail"
	class:visible
	data-native-cover={visible ? "cut" : undefined}
	role="navigation"
	aria-label={m.shell_chrome_workspace_rail_workspace_switcher()}
	onmouseenter={onRailEnter}
	onmouseleave={onRailLeave}
>
	<!-- IDE workspace -->
	<button
		class="item"
		class:active={ws.appMode === "ide"}
		onclick={() => setMode("ide")}
		aria-label={m.shell_chrome_workspace_rail_ide_workspace()}
		title={titled(m.shell_chrome_workspace_rail_ide_workspace(), m.shell_chrome_workspace_rail_ide_shortcut)}
	>
		<div class="pill" aria-hidden="true"></div>
		<CodeXml size={24} />
	</button>

	<div class="separator" aria-hidden="true"></div>

	<!-- Atlas Crew workspace. The count is a corner badge beside the button, not text inside it: inside, the kit's audit
	     takes it for the button's label and finds it far from the middle. -->
	<div class="slot">
		<button
			class="item"
			class:active={ws.appMode === "crew"}
			onclick={() => setMode("crew")}
			aria-label={m.shell_chrome_workspace_rail_atlas_crew_workspace()}
			title={titled(
				m.shell_chrome_workspace_rail_atlas_crew_workspace(),
				m.shell_chrome_workspace_rail_atlas_crew_shortcut,
			)}
		>
			<div class="pill" aria-hidden="true"></div>
			<CrewFlag size={34} />
		</button>
		{#if needsYouCount > 0}
			<span
				class="crew-badge needs-badge"
				role="img"
				aria-label={m.shell_chrome_workspace_rail_crewmates_need_you({ count: needsYouCount })}
			>
				{needsYouCount > 9 ? "9+" : needsYouCount}
			</span>
		{/if}
	</div>
</div>

<style>
	/* A short pill at the left edge, under the traffic lights: always there, so the hidden rail is findable.
	   It grows and brightens when the pointer reaches the edge (the hot-zone sits above it), and turns red
	   when a crewmate needs you. */
	.edge-handle {
		left: 2px;
		top: 50%;
		translate: 0 -50%;
		width: 3px;
		height: 28px;
		opacity: 0.35;
		z-index: 1700;
		transition:
			opacity 150ms ease,
			height 150ms ease,
			background 150ms ease;
	}
	.hot-zone:hover + .edge-handle {
		opacity: 0.9;
		height: 40px;
	}
	.edge-handle.alert {
		background: var(--ca-semantic-error, #e03131);
		opacity: 0.9;
	}
	.edge-handle.hidden {
		opacity: 0;
	}
	/* First run only: names the handle. */
	.edge-hint {
		/* keep the vertical centering: `translate` is separate from `transform` */
		--crew-hint-from: translateX(-6px);
		left: 12px;
		top: 50%;
		translate: 0 -50%;
		z-index: 1700;
		padding: 5px 10px;
	}
	/* Hot-zone: fixed thin strip at window left edge, triggers rail expand */
	.hot-zone {
		position: fixed;
		left: 0;
		top: 0;
		width: 6px;
		height: 100%;
		/* Above full-window layers (the Atlas Crew onboarding, 1600) so the rail can always be summoned. */
		z-index: 1701;
		pointer-events: all;
		cursor: default;
	}

	/* When rail is expanded, hot-zone becomes inactive so it doesn't steal events */
	.hot-zone.inactive {
		pointer-events: none;
	}

	/* Rail: a fixed column under everything else's slide; it moves by transform only (no layout per frame). */
	.rail {
		position: fixed;
		left: 0;
		top: 0;
		bottom: 0;
		width: 72px;
		z-index: 1700;
		overflow: hidden;
		transform: translateX(-100%);
		/* ease-out = CoreAnimation's easeOut, which the native terminals use for the same slide (term_slide). */
		transition: transform 180ms ease-out;

		background: color-mix(in oklab, var(--ca-surface-sunken) 100%, black 4%);
		border-right: 0.5px solid var(--ca-outline-subtle);

		display: flex;
		flex-direction: column;
		align-items: center;
		/* Below the macOS traffic lights: under the sidebar's title band. */
		padding: calc(var(--title-pad) + var(--title-row) + 4px) 0 8px;
		gap: 8px;
	}

	.rail.visible {
		transform: none;
	}
	@media (prefers-reduced-motion: reduce) {
		.rail {
			transition: none;
		}
	}
	/* Windows and Linux: the page's own title row above, no traffic lights to clear. */
	:global(html.opaque-window) .rail {
		padding-top: 8px;
	}

	/* The Crew tile and its corner badge. */
	.slot {
		position: relative;
		flex: none;
		width: 48px;
		height: 48px;
	}

	/* Each workspace tile: 48x48, circle → rounded-square on hover/active */
	.item {
		position: relative;
		width: 48px;
		height: 48px;
		flex: none;
		display: flex;
		align-items: center;
		justify-content: center;
		cursor: default;
		border-radius: 50%;
		border: none;
		background: none;
		color: var(--ca-text-secondary);
		transition:
			border-radius 150ms ease,
			background 150ms ease,
			color 150ms ease;
	}

	.item:hover {
		border-radius: 16px;
		background: var(--ca-vibrancy-fill);
		color: var(--ca-text-primary);
	}

	.item.active {
		border-radius: 16px;
		background: var(--ca-brand-main);
		color: var(--ca-surface-base);
	}

	/* Discord pill: flush with the window's left edge, with a gap before the tile (tile starts 12 px in). */
	.pill {
		position: absolute;
		left: -12px;
		top: 50%;
		transform: translateY(-50%);
		width: 4px;
		border-radius: 0 4px 4px 0;
		background: var(--ca-text-primary);
		transition: height 150ms ease;
		height: 0;
	}

	.item.active .pill {
		height: 40px;
	}

	.item:hover:not(.active) .pill {
		height: 20px;
	}

	/* Separator line between IDE and Crewmates (32px wide, 2px tall, centered) */
	.separator {
		width: 32px;
		height: 2px;
		border-radius: 1px;
		background: color-mix(in oklab, var(--ca-outline-subtle) 80%, transparent);
		flex: none;
		margin: 2px 0;
	}

	/* Needs-you badge: red circle at bottom-right of tile */
	.needs-badge {
		position: absolute;
		bottom: 2px;
		right: 2px;
		/* Dark ring cut in the rail color */
		box-shadow: 0 0 0 2px color-mix(in oklab, var(--ca-surface-sunken) 100%, black 4%);
		pointer-events: none;
	}
</style>
