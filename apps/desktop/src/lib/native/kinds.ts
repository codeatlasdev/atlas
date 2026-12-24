/**
 * The built-in kinds, as the reconciler sees them (`reconcileNatives`, `surface.ts`). Imported once by the shell
 * (`shell/session.svelte.ts`), so the reconciler knows them even before any terminal or browser component has been
 * loaded: a view that outlived a webview reload has to be found by a page that has not mounted its panes yet.
 *
 * A new kind adds its own `registerNativeKind` call here (or next to its adapter): the `list` of its live views on the
 * Rust side, and what to do with one nobody owns.
 */
import { invoke } from "@tauri-apps/api/core";
import { gpu } from "#lib/stores/gpu.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { forgetView } from "./handover.ts";
import { reconcileSoon, registerNativeKind } from "./surface.ts";

// A terminal view nobody owns is closed (its pty lives on in hostd), unless its tab is only between panes: then it is
// parked, and the pane that mounts the tab takes it over (`term_open` on an open tab moves the view it has).
registerNativeKind({
	kind: "terminal",
	list: () => invoke<string[]>("term_list"),
	orphan: (tab) =>
		ws.tab(tab)
			? invoke("term_bounds", { tab, x: 0, y: 0, w: 0, h: 0, visible: false })
			: invoke("term_close", { tab }),
});

/**
 * A terminal's pane is going away. A tab that stays (a split, a move to another group) keeps its view on screen for the
 * pane that mounts it next: closing it showed an empty slot while a new surface, font and replay were built. A view no
 * pane takes by the next paint is the reconciler's.
 */
export function releaseTerminal(tab: string, call: typeof invoke): Promise<unknown> {
	// (`gpu.failed`: the pane is xterm.js from now on, nobody takes the view over.)
	if (!ws.tab(tab) || gpu.failed) {
		forgetView(`terminal\u0000${tab}`);
		return call("term_close", { tab });
	}
	reconcileSoon({ ready: ws.loaded });
	return Promise.resolve();
}

// A browser view nobody owns is parked, never closed: its page survives (the tab may only be re-parented).
registerNativeKind({
	kind: "browser",
	list: () => invoke<string[]>("browser_list"),
	orphan: (tab) => invoke("browser_park", { tab }),
});
