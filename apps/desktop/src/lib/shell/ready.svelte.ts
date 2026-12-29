import { invoke } from "@tauri-apps/api/core";
import { bootMark } from "#lib/boot.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { themes } from "#lib/stores/theme.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** How often a page that is not ready yet says it is alive; well under the watchdog's 30 s. */
export const ALIVE_EVERY_MS = 5000;

/**
 * For the boot trace: the first painted frame of the real layout (frames only come once the window is shown), then the
 * first task after it, when a key press would be handled. The start bench's view probe runs after that.
 */
function markInputReady() {
	if (!window.__ATLAS_BOOT__) return;
	requestAnimationFrame(() =>
		requestAnimationFrame(() => {
			bootMark("screen:useful");
			setTimeout(() => {
				bootMark("input:ready");
				const dirs = window.__ATLAS_BENCH__;
				if (dirs) void import("#lib/shell/startProbe.ts").then((p) => p.probeViews(dirs));
			}, 0);
		}),
	);
}

/**
 * Tell Rust the window can be shown: the real theme is resolved and the registry and workspace
 * are in, so the first painted frame is the final layout (no skeleton, no default theme). Two
 * animation frames let Svelte flush and the compositor paint it. Rust shows the window anyway
 * after its own deadline (`boot.rs`), so a failing load never leaves it hidden.
 *
 * Until then it says every few seconds that it is still loading (`app_loading`): many projects, a slow SSH host or a
 * busy Mac can take longer than the watchdog's wait, and a page that runs is not the blank window it warns about.
 */
export function startReadyGate(): () => void {
	let sent = false;
	// Not `clock.every`: it rests while the window is hidden, and the window is hidden for the whole boot.
	// ast-grep-ignore: raw-set-interval
	const beat = setInterval(() => void invoke("app_loading").catch(() => {}), ALIVE_EVERY_MS);
	const stop = $effect.root(() => {
		$effect(() => {
			if (sent || !themes.ready || !store.loaded || !ws.loaded) return;
			sent = true;
			clearInterval(beat);
			bootMark("ready:gate");
			// Not after a frame: WebKit suspends rendering while the window is hidden, so a frame
			// would only ever come after the show. Svelte has flushed the DOM by the next task.
			setTimeout(
				() =>
					void invoke("app_ready")
						.then(markInputReady)
						.catch(() => {}),
				0,
			);
		});
	});
	return () => {
		clearInterval(beat);
		stop();
	};
}
