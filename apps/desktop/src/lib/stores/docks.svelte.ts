/**
 * Zed-style docks around the worktree's pane tree: left (project / git panels),
 * bottom (a terminal tab group). Also pane zoom and the
 * centered layout. Persisted per app in localStorage.
 *
 * The Arc-style spaces `sidebar` sits outside the worktree, pinned by default. When it is not,
 * `peek` slides it over the content from the window's left edge.
 */
import { clampSize, DOCK_DEFAULTS, type DockSide } from "#lib/docksize.ts";

const KEY = "atlas.docks";

export type LeftPanel = "explorer" | "scm" | "search";

interface DockState {
	left: boolean;
	leftPanel: LeftPanel;
	bottom: boolean;
	/** Left dock width in px. */
	leftSize: number;
	/** Bottom dock height in px. */
	bottomSize: number;
	/** The focused pane fills the worktree area (docks hidden). */
	zoomed: boolean;
	centered: boolean;
	/** Spaces sidebar (window edge, left) pinned beside the content; false = hidden, peeks on hover. */
	sidebar: boolean;
	/** The project icons at the bottom of that sidebar are folded away (`SpaceDots`). */
	spacesCollapsed: boolean;
	/** The crew servers of last time: their tiles keep their places until the crew is read, so nothing moves. */
	stripServers: { key: string; name: string }[];
}

const defaults: DockState = {
	left: false,
	leftPanel: "explorer",
	bottom: false,
	leftSize: DOCK_DEFAULTS.left,
	bottomSize: DOCK_DEFAULTS.bottom,
	zoomed: false,
	centered: false,
	sidebar: true,
	spacesCollapsed: false,
	stripServers: [],
};

function load(): DockState {
	try {
		const saved = JSON.parse(localStorage.getItem(KEY) ?? "{}");
		return {
			...defaults,
			...saved,
			leftSize: clampSize("left", saved.leftSize ?? defaults.leftSize),
			zoomed: false,
		};
	} catch {
		return { ...defaults };
	}
}

export const docks = $state<DockState>(load());

/** Transient edge-peek of a hidden sidebar; never persisted. */
export const peek = $state({ left: false });

$effect.root(() => {
	$effect(() => {
		const { zoomed: _, ...keep } = docks;
		localStorage.setItem(KEY, JSON.stringify(keep));
	});
});

/** What the left dock showed before the search, for `leaveSearch`. */
let beforeSearch: { panel: LeftPanel; open: boolean } = { panel: "explorer", open: true };

/** Show `panel` in the left dock and open the dock. */
export function showLeftPanel(panel: LeftPanel) {
	if (panel === "search" && docks.leftPanel !== "search")
		beforeSearch = { panel: docks.leftPanel, open: docks.left };
	docks.leftPanel = panel;
	docks.left = true;
}

/** Escape in the search: back to what was there before it, the closed dock included. */
export function leaveSearch() {
	docks.leftPanel = beforeSearch.panel;
	docks.left = beforeSearch.open;
}

/** Show `panel` in the left dock; toggles the dock off if it is already showing it. */
export function toggleLeftPanel(panel: LeftPanel) {
	if (docks.left && docks.leftPanel === panel) docks.left = false;
	else showLeftPanel(panel);
	docks.zoomed = false;
}

const explorerShown = new Set<string>();

/**
 * A plain folder is its files: the first time one is selected in this window the explorer opens in the left dock. Once
 * per folder, so a user who closes it is not overruled the next time he comes back.
 */
export function showExplorerOnce(worktreeId: string) {
	if (explorerShown.has(worktreeId)) return;
	explorerShown.add(worktreeId);
	showLeftPanel("explorer");
}

/** Toggle one dock (and leave pane zoom). */
export function toggleDock(side: DockSide) {
	// Zoom hides every dock: the button brings its own back, whatever was open under it.
	docks[side] = docks.zoomed || !docks[side];
	docks.zoomed = false;
}

/** Pin / hide the spaces sidebar. Hiding from a peek keeps it visible until the pointer leaves. */
export function toggleSidebar() {
	docks.sidebar = !docks.sidebar;
	peek.left = false;
}

/** All docks: if any is open, close all; else open all. */
export function toggleAllDocks() {
	const any = docks.left || docks.bottom;
	docks.left = docks.bottom = !any;
	docks.zoomed = false;
}
