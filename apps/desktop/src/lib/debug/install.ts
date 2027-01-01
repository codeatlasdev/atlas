/**
 * The page side of `atlas desktop debug` and the capture driver, installed by the session in debug and dev builds
 * only. Loaded apart from the startup bundle.
 */
import { toast } from "@codeatlasdev/ui";
import { errors } from "#lib/errors/errors.svelte.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { onboarding } from "#lib/onboarding/state.svelte.ts";
import { ask, confirmDialog, promptDialog } from "#lib/stores/ask.svelte.ts";
import { discovery } from "#lib/stores/discovery.svelte.ts";
import { welcome } from "#lib/onboarding/firstRunState.svelte.ts";
import { sound } from "#lib/sound/sound.svelte.ts";
import { prefs } from "#lib/stores/prefs.svelte.ts";
import { themes } from "#lib/stores/theme.svelte.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import { editors } from "#lib/symbols.ts";
import { lsp, docOf } from "#lib/lsp/client.svelte.ts";
import { navigator as jumps } from "#lib/lsp/history.ts";
import * as captureDom from "#lib/capture/dom.ts";
import * as agentDebug from "#lib/debug/agent.ts";
import { runSelectionBench, type BenchEnv } from "#lib/debug/selectionBench.ts";
import { idleFloor, runGesture, type GestureRunOpts } from "#lib/debug/gestureRun.ts";
import { swipeDebug } from "#lib/shell/nativeSwipe.ts";
import { docks } from "#lib/stores/docks.svelte.ts";
import { easeInOutCubic } from "#lib/capture/motion.ts";

interface Stores {
	ws: typeof import("#lib/stores/workspace.svelte.ts").ws;
	store: typeof import("#lib/stores/projects.svelte.ts").store;
	agents: typeof import("#lib/stores/agents.svelte.ts").agents;
	worktrees: typeof import("#lib/stores/worktrees.svelte.ts").worktrees;
	api: typeof import("#lib/api.ts").api;
	host: typeof import("#lib/host.ts").host;
	crew: typeof import("#lib/stores/crew.svelte.ts").crew;
}

export function installDebug(stores: Stores): void {
	const { ws } = stores;
	// `__atlas` and the page side of `atlas desktop debug wait|click|type|a11y|perf|state|rect` (lib/debug/agent.ts).
	if ("__ATLAS_DEBUG__" in window) {
		Object.assign(window, {
			__atlas: {
				...stores,
				shell,
				docks,
				prefs,
				themes,
				updates,
				/** The overlays `scripts/contrast-audit.ts` opens: dialogs (`ask`), the project scan and the kit's toasts. */
				ask,
				confirmDialog,
				promptDialog,
				discovery,
				toast,
				/** The first-run flow and its persisted state, for `atlas desktop debug eval`. */
				onboarding,
				welcome,
				sound,
				/** Live CodeMirror views by `worktreeId:path`, the LSP state and the jump history (scripts/validate-goto-definition.ts). */
				editors,
				lsp,
				docOf,
				jumps,
				/** Make tab `id` throw on its next render (`on = false` heals it); exercises the error boundaries. */
				crashTab: (id: string, on = true) => (on ? (errors.crashing[id] = true) : delete errors.crashing[id]),
				/** Reject from a timer: no boundary can catch it, so it surfaces as the toast. */
				throwLater: (msg = "Debug: uncaught error from a timer") =>
					setTimeout(() => void Promise.reject(new Error(msg)), 0),
			},
		});
		Object.assign(window, {
			__atlasDebug: {
				...agentDebug,
				perf: agentDebug.perfRecorder(),
				state: () => agentDebug.stateSummary(stores),
				view: () => ({ w: innerWidth, h: innerHeight, scale: devicePixelRatio }),
				/** A→B→A space selections: per-selection flush, main-thread stall and DOM churn (`scripts/selection-bench.ts`). */
				selectionBench: (o: Omit<BenchEnv, "shell"> = {}) => runSelectionBench({ shell, ...o }),
				/** One replayed gesture trace into the real engine, with frame/stall/reflow/transform recording (`scripts/gesture-bench.ts`). */
				gesture: (o: GestureRunOpts) => runGesture({ shell, ws, ...o }),
				swipe: swipeDebug,
				idleFloor,
			},
		});
	}
	// the DOM driver scripted recordings use (lib/capture); Studio's coded scenes call it through the debug bridge
	Object.assign(window, { __atlasCapture: { ...captureDom, easeInOutCubic } });
}
