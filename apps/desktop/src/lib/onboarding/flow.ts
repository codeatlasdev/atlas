/**
 * The first-run flow as a state machine, and the summary it shows. Pure: the Svelte layer feeds it events.
 *
 *   welcome ──scan──▶ scanning ──scanned(n>0)──▶ results ──added──▶ agent ──continue──▶ done
 *      ▲                 │  └──scanned(0)──▶ empty ──scan──▶ scanning
 *      └──cancel/failed──┘
 *   `skip` reaches done from anywhere; a project added from any step goes to `agent`.
 */
import type { Found } from "#lib/components/sidebar/discovery.ts";
import { m } from "#lib/i18n/m.ts";

export type Phase = "welcome" | "scanning" | "empty" | "results" | "agent" | "done";

export type Event =
	| { t: "scan" }
	| { t: "scanned"; projects: number }
	| { t: "scan-failed" }
	| { t: "cancel" }
	| { t: "added" }
	| { t: "continue" }
	| { t: "skip" };

export const INITIAL: Phase = "welcome";

/** Next phase; an event that does not apply to `phase` leaves it unchanged. */
export function next(phase: Phase, ev: Event): Phase {
	if (phase === "done") return "done";
	if (ev.t === "skip") return "done";
	if (phase === "agent") return ev.t === "continue" ? "done" : phase;
	if (ev.t === "added") return "agent";
	switch (phase) {
		case "welcome":
		case "empty":
		case "results":
			return ev.t === "scan" ? "scanning" : phase;
		case "scanning":
			if (ev.t === "scanned") return ev.projects > 0 ? "results" : "empty";
			return ev.t === "cancel" || ev.t === "scan-failed" ? "welcome" : phase;
	}
}

export interface ScanSummary {
	/** Folders with an atlas.yaml that are not packages inside another project. */
	projects: number;
	/** Services across those projects (a broken config adds none). */
	services: number;
	/** Folders without an atlas.yaml that could use Atlas. */
	candidates: number;
	/** Projects whose atlas.yaml did not parse. */
	broken: number;
	nested: number;
	/** The newest projects, at most `limit`, for the live list. */
	top: Found[];
	/** Projects beyond `limit`, for "and 7 more". */
	hidden: number;
}

/** What the scan found so far, shaped for the hero: counts plus the few newest projects worth naming. */
export function summarize(found: Found[], limit = 6): ScanSummary {
	const configured = found.filter((f) => f.has_config);
	const top = configured.filter((f) => !f.nested);
	const sorted = [...top].sort(
		(a, b) => (b.modified ?? 0) - (a.modified ?? 0) || a.name.localeCompare(b.name),
	);
	return {
		projects: top.length,
		services: top.reduce((n, f) => n + (f.error ? 0 : f.services), 0),
		candidates: found.length - configured.length,
		broken: top.filter((f) => f.error).length,
		nested: configured.length - top.length,
		top: sorted.slice(0, limit),
		hidden: Math.max(0, sorted.length - limit),
	};
}

/**
 * What the results step offers: valid, top-level folders not yet in Atlas, newest first. Folders without an atlas.yaml
 * count: the deck promises "Open a folder and Atlas runs it", and most machines have no atlas.yaml at all, so
 * counting only configured folders sent exactly those users to "No projects found yet".
 */
export function onboardingChoices(found: Found[], registered: ReadonlySet<string>): Found[] {
	return found
		.filter((f) => !registered.has(f.path) && !f.error && !f.nested)
		.sort((a, b) => (b.modified ?? 0) - (a.modified ?? 0) || a.name.localeCompare(b.name));
}

/**
 * Every stack `stack_of` (crates/atlas-desktop/src/cmds/discover.rs) can name, as the label of a found project. The wire
 * values stay English; flow.test.ts reads the Rust function, so a new stack fails there until it has a message.
 */
export const STACK_MESSAGES: Record<string, () => string> = {
	node: () => m.onboarding_flow_stack_node(),
	rust: () => m.onboarding_flow_stack_rust(),
	go: () => m.onboarding_flow_stack_go(),
	python: () => m.onboarding_flow_stack_python(),
	compose: () => m.onboarding_flow_stack_compose(),
};

/** The result row's meta: services for a configured project, the detected stack for a folder without one. */
export function choiceMeta(f: Pick<Found, "has_config" | "services" | "stack">): string {
	if (f.has_config) return m.onboarding_flow_services({ count: f.services });
	return f.stack && Object.hasOwn(STACK_MESSAGES, f.stack)
		? STACK_MESSAGES[f.stack]!()
		: m.onboarding_flow_project_folder();
}

/**
 * Whether the first-run screens (overlay, standing hero) may decide anything: settings and the project list loaded,
 * and the list is a real one. A registry that could not be read leaves the store "loaded" with no projects, which
 * looks exactly like a first run; `listError` is what tells them apart.
 */
export function firstRunReady(
	settingsLoaded: boolean,
	listLoaded: boolean,
	listError: string | null,
): boolean {
	return settingsLoaded && listLoaded && !listError;
}

/**
 * Whether the welcome overlay is up. A first run is "welcome never finished and nothing added yet"; once it
 * adds the first project the overlay stays for the last step (`agent`), even though the welcome is already saved as
 * finished by then ([`welcomeFinished`]).
 *
 * `fromOverlay`: the flow began in the overlay. The standing Hero (welcome done, no project) walks the same phases,
 * but a returning user adding a folder there must not get the first-run overlay.
 */
export function showWelcome(
	state: { done: boolean },
	loaded: boolean,
	projectCount: number,
	phase: Phase,
	adding = false,
	fromOverlay = false,
): boolean {
	// Agent instances never need the onboarding flow.
	if (typeof window !== "undefined" && "__ATLAS_AGENT__" in window && window.__ATLAS_AGENT__) return false;
	if (!loaded || phase === "done") return false;
	// The project list grows BEFORE the phase moves to `agent`: in that gap the overlay stays.
	if (fromOverlay && (adding || phase === "agent")) return true;
	return projectCount === 0 && !state.done;
}

/** Whether reaching `phase` means the welcome is over and must be saved as such: a project was added, or it was left. */
export const welcomeFinished = (phase: Phase): boolean => phase === "agent" || phase === "done";

/** The event Esc raises at `phase`, or null. Esc stops a scan before it dismisses anything. */
export function escapeEvent(phase: Phase): Event | null {
	if (phase === "done") return null;
	return phase === "scanning" ? { t: "cancel" } : { t: "skip" };
}

/** What Enter does at `phase`: the step's one primary action, named for the view to run. */
export function primaryEvent(phase: Phase): "scan" | "init" | "add" | "continue" | null {
	switch (phase) {
		case "welcome":
			return "scan";
		case "empty":
			return "init";
		case "results":
			return "add";
		case "agent":
			return "continue";
		default:
			return null;
	}
}

/**
 * Whether the main pane shows a plain "add your first project" state: no project, lists loaded, and neither the
 * first-run overlay nor the standing Hero owns the screen. That is every no-project window where the welcome flow
 * does not run (agent instances, a welcome never finished but dismissed), which showed a blank pane (1.5.0-alpha.26).
 */
export function showFirstProject(
	state: { done: boolean },
	loaded: boolean,
	projectCount: number,
	overlayUp: boolean,
): boolean {
	return loaded && projectCount === 0 && !overlayUp && !showStanding(state, loaded, projectCount);
}

/** Whether the main pane shows the standing empty state: no project, lists loaded, and the first-run overlay is over. */
export function showStanding(state: { done: boolean }, loaded: boolean, projectCount: number): boolean {
	return loaded && projectCount === 0 && state.done;
}

/** `data-testid` of a phase's stage: `welcome-<phase>`. Scripted recordings wait on these instead of timing guesses. */
export const testId = (phase: string) => `welcome-${phase}`;

/** `data-testid` of each control a recording clicks. */
export const ACTIONS = {
	scan: "welcome-action-scan",
	addFolder: "welcome-action-add-folder",
	init: "welcome-action-init",
	add: "welcome-action-add",
	skip: "welcome-action-skip",
	finish: "welcome-action-finish",
} as const;
