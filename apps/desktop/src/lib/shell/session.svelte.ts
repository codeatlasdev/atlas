/**
 * App session lifecycle of the main window: boots the stores and native integrations, then
 * keeps the workspace, registry, dock badge and window theme in sync. Returns one cleanup.
 */
import { colorScheme, toast } from "@codeatlasdev/ui";
import { nativeFeel } from "@codeatlasdev/ui/kit";
import { allowContextMenu } from "#lib/contextMenu.ts";
import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { untrack } from "svelte";
import { api, errText } from "#lib/api.ts";
import { bootMark } from "#lib/boot.ts";
import { reconcile as reconcileBrowsers } from "#lib/browserSync.ts";
import "#lib/native/kinds.ts";
import { reconcileSoon } from "#lib/native/surface.ts";
import { startGround } from "#lib/native/ground.ts";
import { startHitMap } from "#lib/native/hit.ts";
import { gpu } from "#lib/stores/gpu.svelte.ts";
import { startNativeClicks } from "#lib/nativeClicks.ts";
import { startNativeFocus } from "#lib/native/focus.ts";
import { allNativeSurfaces } from "#lib/native/surface.ts";
import { host } from "#lib/host.ts";
import { startErrorHandler } from "#lib/errors/errors.svelte.ts";
import { loadKeymap, register, type Command } from "#lib/keymap.svelte.ts";
import { startCtl } from "#lib/ctl.ts";
import { startAutoCleanup } from "#lib/stores/autoCleanup.svelte.ts";
import { startMenu } from "#lib/menu.svelte.ts";
import { startModalWatch } from "#lib/modalOpen.ts";
import { metrics } from "#lib/panel/metrics.svelte.ts";
import { offerGhostty, startThemeCommands } from "#lib/shell/themeCommands.svelte.ts";
import { followSelection } from "#lib/shell/selection.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { here } from "#lib/shell/here.svelte.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { browserPrefs } from "#lib/stores/browser.svelte.ts";
import { initHostStatus } from "#lib/stores/hostStatus.svelte.ts";
import { onboarding } from "#lib/onboarding/state.svelte.ts";
import { sound } from "#lib/sound/sound.svelte.ts";
import { loadPrefs } from "#lib/stores/prefs.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { quick } from "#lib/stores/quick.svelte.ts";
import { themes } from "#lib/stores/theme.svelte.ts";
import { nativeAppearance } from "#lib/theme/ground.ts";
import { startTrayFeed } from "#lib/stores/trayFeed.svelte.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { lsp } from "#lib/lsp/client.svelte.ts";
import { hooks, worktrees } from "#lib/stores/worktrees.svelte.ts";

/**
 * The live stores, shared with `ctl.ts` (HMR-safe). Debug and dev builds also get the page side of
 * `atlas desktop debug` and the capture driver, loaded apart: a release never downloads them at startup.
 */
function exposeStores(loadingCrew: Promise<typeof import("#lib/stores/crew.svelte.ts").crew>) {
	const stores = { ws, store, agents, worktrees, api, host };
	Object.assign(window, { __atlasCtlStores: stores });
	if ("__ATLAS_DEBUG__" in window || import.meta.env.DEV)
		void Promise.all([import("#lib/debug/install.ts"), loadingCrew]).then(([d, crew]) =>
			d.installDebug({ ...stores, crew }),
		);
}

/** Reactive syncs between the workspace, the project registry and the OS. */
function syncEffects() {
	// The native window material follows the window appearance, not CSS: a fixed mode pins it to the theme's
	// appearance, system mode leaves it to macOS (theme/ground.ts).
	$effect(() => {
		getCurrentWindow()
			.setTheme(nativeAppearance(colorScheme.preference, themes.current?.appearance))
			.catch(() => {});
	});

	// Once, right after the workspace loads: close native browser views whose tab is gone
	// (closed while the app was down, ⌘W racing a reload). Reconciling against an empty tab
	// list would close every live view, hence the wait; `untrack` keeps later tab changes
	// from re-running it (those close their own view through `closeTab`).
	$effect(() => {
		if (!ws.loaded) return;
		untrack(
			() =>
				void reconcileBrowsers(
					invoke,
					ws.doc.tabs.filter((t) => t.kind === "browser").map((t) => t.id),
				).catch(() => {}),
		);
	});

	// Dock badge = unread worktrees.
	$effect(() => {
		const n = ws.doc.worktrees.filter((w) => w.unread).length;
		void invoke("set_badge", { count: n }).catch(() => {});
	});

	// Registry entries (main checkouts + linked worktrees) mirror into the workspace.
	$effect(() => {
		const projects = store.projects;
		if (ws.loaded && store.loaded) untrack(() => worktrees.sync(projects));
	});

	// Import worktrees created outside Atlas, once per repo.
	const imported: Record<string, true> = {};
	$effect(() => {
		if (!store.loaded) return;
		for (const p of store.projects)
			if (!p.parent && !imported[p.id]) {
				imported[p.id] = true;
				void worktrees.importNow(p.id);
			}
	});

	// Selection follows the sidebar; a fresh worktree opens its default tab.
	$effect(() => {
		// What a new selection depends on; `followSelection` reads the rest untracked.
		void [store.selected, ws.loaded, store.loaded, store.projects.length];
		untrack(followSelection);
	});

	// Remember the places visited for ⌘[ / ⌘] and Back: views, and (worktree, tab) of the workbench.
	$effect(() => {
		const page = here.page;
		if (page) return untrack(() => shell.note({ worktreeId: "", tabId: null, page }));
		const w = ws.selected;
		if (!w || ws.view !== "worktree") return;
		const tabId = ws.focusedGroup(w.id)?.activeTab ?? null;
		untrack(() => shell.note({ worktreeId: w.id, tabId }));
	});
}

/**
 * The shell commands (and their ~100 labels) load right after the first paint: the registry is only read by a key
 * chord, the palette and the shortcut list, and none of them needs it before the shell shows. The crew's commands,
 * which have no default key, arrive after them. Returns what takes them all back.
 */
function registerLate(): () => void {
	let stopped = false;
	const registered: (() => void)[] = [];
	const add = (commands: () => Command[]) => {
		if (!stopped) registered.push(register(commands()));
	};
	void import("#lib/shell/commands.svelte.ts").then(({ shellCommands }) => {
		add(shellCommands);
		void import("#lib/place/commands.ts").then(({ crewCommands }) => add(crewCommands));
	});
	return () => {
		stopped = true;
		registered.forEach((off) => off());
	};
}

export function startSession(): () => void {
	const fail = (e: unknown) => toast.error(errText(e));
	let stopped = false;
	bootMark("session:start");
	store.init().then(() => bootMark("projects:loaded"), fail);
	updates.init().catch(fail);
	ws.init().then(() => bootMark("workspace:loaded"), fail);
	agents.init().catch(fail);
	// The crew's store (its servers, groups and audit) is not needed to draw the shell: it is read right after.
	const loadingCrew = import("#lib/stores/crew.svelte.ts").then(({ crew }) => {
		if (!stopped) crew.init().catch(fail);
		return crew;
	});
	loadingCrew.catch(fail);
	quick.init().catch(fail);
	const stopSound = sound.init().then(
		(f) => {
			sound.signature();
			return f;
		},
		() => () => {},
	);
	browserPrefs.init().catch(() => {});
	const stopHostStatus = initHostStatus().then(
		(f) => {
			bootMark("host:status");
			return f;
		},
		() => () => {},
	);
	// A webview reload leaves native browser views from the last page behind, at the old
	// rects. Park them at once; the reconcile effect closes the orphans once the
	// workspace has loaded, and each live tab's BrowserTab re-adopts and re-places its own.
	void invoke("browser_hide_all").catch(() => {});
	startCtl().catch(() => {});
	loadKeymap().catch(() => {});
	const stopMenu = startMenu();
	const stopModalWatch = startModalWatch();
	loadPrefs().catch(() => {});
	themes.init().then(offerGhostty, fail);
	const unregister = registerLate();
	const stopThemeCommands = startThemeCommands();
	hooks.launchAgent = (id, agent, prompt) => agents.launch(id, agent, { prompt });
	exposeStores(loadingCrew);
	const stopFeel = nativeFeel({ blockZoom: true, allowContextMenu });
	// A press on a terminal/browser closes menus and popovers like a press on the page does.
	const stopNativeClicks = startNativeClicks();
	// A press on a native view gives it the keyboard, even when a closing menu restores focus to its trigger.
	const stopNativeFocus = startNativeFocus({ surfaces: allNativeSurfaces });
	// Native views sit below the page, which is transparent over their slots (macOS; the other platforms keep the opaque
	// page and their own child views above it). The hit map tells the Rust router what the page owns over a slot.
	const mac = !document.documentElement.classList.contains("opaque-window");
	const stopGround = mac
		? startGround((rgba) => void invoke("natives_ground", { rgba }).catch(() => {}))
		: () => {};
	// Off macOS nothing routes input, but the browser's child webview follows the overlays (`browserSync.ts`).
	const stopHitMap = startHitMap((cmd, args) =>
		mac ? invoke(cmd, args as Record<string, unknown>) : Promise.resolve(),
	);
	// Linux: the native terminal is a Wayland subsurface BELOW the page, and the page is transparent over its slot like on
	// macOS. Only where Rust says it is in use (a Wayland session, the setting on at launch, so the window is see-through),
	// known after one round trip (the capability code loads lazily, off the startup bundle). Rust routes no input: the
	// child surface has an empty input region.
	let stopLinuxGround = () => {};
	if (!mac)
		void import("#lib/stores/gpuControl.ts")
			.then((c) => c.detectGpu())
			.then(() => {
				if (!stopped && gpu.supported)
					stopLinuxGround = startGround((rgba) => void invoke("natives_ground", { rgba }).catch(() => {}));
			});
	// The window came back (another app, a Space, minimize): no native view may be left up without an owner.
	const reconcile = () => {
		if (document.visibilityState === "visible") reconcileSoon({ ready: ws.loaded });
	};
	window.addEventListener("focus", reconcile);
	document.addEventListener("visibilitychange", reconcile);
	const stopTray = startTrayFeed();
	const stopDock = import("#lib/stores/dockFeed.svelte.ts").then(({ startDockFeed }) =>
		stopped ? () => {} : startDockFeed(),
	);
	// The popover's sparklines need samples even with no Panel open.
	const stopMetrics = metrics.start();
	const stopEffects = $effect.root(syncEffects);
	const stopErrors = startErrorHandler();
	const stopAutoCleanup = startAutoCleanup();
	return () => {
		stopped = true;
		unregister();
		stopThemeCommands();
		void stopMenu.then((f) => f());
		stopModalWatch();
		void stopHostStatus.then((f) => f());
		void stopSound.then((f) => f());
		store.dispose();
		updates.dispose();
		ws.dispose();
		agents.dispose();
		void loadingCrew.then(
			(crew) => crew.dispose(),
			() => {},
		);
		stopFeel();
		stopNativeClicks();
		stopNativeFocus();
		stopHitMap();
		stopGround();
		stopLinuxGround();
		window.removeEventListener("focus", reconcile);
		document.removeEventListener("visibilitychange", reconcile);
		stopErrors();
		stopTray();
		void stopDock.then((f) => f());
		stopMetrics();
		stopEffects();
		stopAutoCleanup();
	};
}
