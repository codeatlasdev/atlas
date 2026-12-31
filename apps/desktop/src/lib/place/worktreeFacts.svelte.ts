/**
 * What deleting each worktree would lose, asked of git only for the list that shows it, a few at a time, and kept
 * while the app runs so that a second visit draws at once.
 */
import { SvelteMap } from "svelte/reactivity";
import { api, type WorktreeRisk } from "#lib/api.ts";

/** `unknown`: git could not answer, so it counts as work. */
export type Kept = WorktreeRisk["kept"] | "unknown";

export const kept = new SvelteMap<string, Kept>();

const AT_ONCE = 4;

/** Ask again about each of `ids`; an earlier answer stays on screen until the new one. `stop` ends the asking. */
export function readKept(ids: readonly string[]): () => void {
	const queue = [...ids];
	let stopped = false;
	async function next(): Promise<void> {
		for (let id = queue.shift(); id !== undefined && !stopped; id = queue.shift()) {
			const answer = await api.worktreeRisk(id).then(
				(r) => r.kept,
				() => "unknown" as const,
			);
			kept.set(id, answer);
		}
	}
	for (let i = 0; i < AT_ONCE; i++) void next();
	return () => (stopped = true);
}
