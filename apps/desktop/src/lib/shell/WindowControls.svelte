<script lang="ts">
	import { invoke } from "@tauri-apps/api/core";
	import { listen } from "@tauri-apps/api/event";
	import { getCurrentWindow } from "@tauri-apps/api/window";
	import { onMount } from "svelte";
	import { m } from "#lib/i18n/m.ts";
	import { IS_WIN } from "#lib/keys.ts";
	import { type MaxState, maxButtonState, watchMaximizeRect } from "./maximizeRect.ts";

	// Windows and Linux draw no title bar (`decorations: false` in tauri.{windows,linux}.conf.json): the page carries
	// the caption buttons in the title row, like Windows 11's own apps. Drag and double-click-to-maximize come from the
	// `data-tauri-drag-region` rows. Windows keeps its native resize borders, shadow and rounded corners; on Linux
	// tauri-runtime-wry's 5 px resize band does the resizing. Not rendered on a Linux tiling WM (`.tiling-wm`).
	const win = getCurrentWindow();
	let maximized = $state(false);
	let maxButton = $state<HTMLButtonElement>();
	/** Windows 11: a native window over the maximize button takes the mouse (snap layouts), so `:hover` never fires. */
	let maxMouse = $state<MaxState>("none");

	onMount(() => {
		const sync = () => void win.isMaximized().then((isMax) => (maximized = isMax));
		sync();
		const off = win.onResized(sync);
		// Windows: tell Rust where the maximize button is (docs/desktop.md, "Windows: the title bar and snap layouts"), and
		// draw the mouse state it sends back. Windows 10 and the others get no native window and a mouse the page sees.
		const stop = IS_WIN
			? watchMaximizeRect({
					button: () => maxButton ?? null,
					invoke,
					fullscreen: () => win.isFullscreen(),
				})
			: undefined;
		const mouse = IS_WIN
			? listen<string>("snap://max", (e) => (maxMouse = maxButtonState(maxMouse, e.payload)))
			: undefined;
		return () => {
			void off.then((f) => f());
			stop?.();
			void mouse?.then((f) => f());
		};
	});

	const toggleLabel = $derived(
		maximized ? m.shell_chrome_window_controls_restore() : m.shell_chrome_window_controls_maximize(),
	);
</script>

<div
	class="controls"
	data-native-cover="cut"
	role="group"
	aria-label={m.shell_chrome_window_controls_window()}
>
	<button
		aria-label={m.shell_chrome_window_controls_minimize()}
		title={m.shell_chrome_window_controls_minimize()}
		onclick={() => void win.minimize()}
	>
		<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M0 5.5h10" /></svg>
	</button>
	<button
		bind:this={maxButton}
		class:hover={maxMouse === "hover"}
		class:press={maxMouse === "press"}
		aria-label={toggleLabel}
		title={toggleLabel}
		onclick={() => void win.toggleMaximize()}
	>
		{#if maximized}
			<svg viewBox="0 0 10 10" aria-hidden="true">
				<path d="M2.5 2.5V1.5a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" />
				<rect x="0.5" y="2.5" width="7" height="7" rx="1" />
			</svg>
		{:else}
			<svg viewBox="0 0 10 10" aria-hidden="true"><rect x="0.5" y="0.5" width="9" height="9" rx="1" /></svg>
		{/if}
	</button>
	<button
		class="close"
		aria-label={m.common_action_close()}
		title={m.common_action_close()}
		onclick={() => void win.close()}
	>
		<svg viewBox="0 0 10 10" aria-hidden="true"><path d="M0.5 0.5l9 9M9.5 0.5l-9 9" /></svg>
	</button>
</div>

<style>
	/* Spans the window pad and the title row (app.css): the buttons reach the top and right edges, so a flick of the
	   pointer into the corner hits Close (Fitts), as in every Windows app. Width: --caption-controls. */
	.controls {
		position: fixed;
		top: 0;
		right: 0;
		z-index: 2000;
		display: flex;
		height: calc(var(--title-pad) + var(--title-row));
		width: var(--caption-controls);
	}
	button {
		flex: 1;
		display: grid;
		place-items: center;
		padding: 0;
		border: 0;
		background: transparent;
		color: var(--ca-text-secondary, currentColor);
		transition:
			background-color 80ms linear,
			color 80ms linear;
	}
	button:hover,
	button.hover {
		background: color-mix(in oklab, currentColor 10%, transparent);
		color: var(--ca-text-primary, currentColor);
	}
	button:active,
	button.press {
		background: color-mix(in oklab, currentColor 6%, transparent);
	}
	/* Windows' red Close: the theme's error colour, text in the on-colour the kit pairs with filled surfaces. */
	.close:hover {
		background: var(--ca-semantic-error);
		color: var(--ca-brand-contrast);
	}
	.close:active {
		background: color-mix(in oklab, var(--ca-semantic-error) 80%, transparent);
		color: var(--ca-brand-contrast);
	}
	svg {
		width: 10px;
		height: 10px;
		fill: none;
		stroke: currentColor;
		stroke-width: 1;
		shape-rendering: geometricPrecision;
	}
</style>
