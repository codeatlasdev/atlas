/**
 * Owns: how a finished task's review reads (hostd's `Review`): the gate's verdict, the profile change, the lines.
 * No Svelte, no stores.
 */
import type { TaskReview } from "#lib/crew.ts";

/** What the gate says: it passed, it failed (with its code), it runs, it has an error of its own, a signal ended it, or the agent never ran it. */
export type GateVerdict =
	| { kind: "passed" }
	| { kind: "failed"; code: number }
	| { kind: "running" }
	| { kind: "error"; reason: string }
	| { kind: "ended" }
	| { kind: "not_run" };

export function gateVerdict(gate: NonNullable<TaskReview["gate"]>): GateVerdict {
	if (gate.ran === false) return { kind: "not_run" };
	if (gate.running) return { kind: "running" };
	if (gate.error) return { kind: "error", reason: gate.error };
	if (gate.exit_code === null || gate.exit_code === undefined) return { kind: "ended" };
	return gate.exit_code === 0 ? { kind: "passed" } : { kind: "failed", code: gate.exit_code };
}

/** `+3 −1`, the lines of a file or of the whole task. */
export function lines(additions: number, deletions: number): string {
	return `+${additions} \u2212${deletions}`;
}

/** How many changed files the list leaves out. */
export function hiddenFiles(review: TaskReview): number {
	return Math.max(0, review.files_total - (review.files?.length ?? 0));
}

/** The review of a task that settled (done, failed or cancelled); none while it is queued, running or waiting on a card. */
export function settledReview(t: { state: string; review?: TaskReview }): TaskReview | undefined {
	return t.state === "done" || t.state === "failed" || t.state === "cancelled" ? t.review : undefined;
}

/** The browser, viewport width and theme a capture was taken with. */
export interface CaptureParts {
	engine: "chromium" | "webkit" | "firefox";
	width: number;
	theme: "light" | "dark";
}

/**
 * What a capture's file name says: the runner writes `<engine>-<width>[px]-<theme>.png` (`-2` and so on when a name
 * repeats). `null` for any other name (a file the agent attached some other way), which is then shown as it is.
 */
export function captureParts(name: string): CaptureParts | null {
	const hit = /^(chromium|webkit|firefox)-(\d{2,5})(?:px)?-(light|dark)(?:-\d+)?\.[a-z0-9]+$/i.exec(name);
	if (!hit) return null;
	return {
		engine: hit[1].toLowerCase() as CaptureParts["engine"],
		width: Number(hit[2]),
		theme: hit[3].toLowerCase() as CaptureParts["theme"],
	};
}

const ENGINE_NAMES = { chromium: "Chromium", webkit: "WebKit", firefox: "Firefox" } as const;

/** The brand spelling of a browser engine (proper names, not translated). */
export function engineName(engine: CaptureParts["engine"]): string {
	return ENGINE_NAMES[engine];
}
