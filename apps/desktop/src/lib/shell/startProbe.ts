/**
 * The start bench's probe (`scripts/linux-startup-bench.ts`, #1529): what switching project, opening Settings and opening
 * the Crew cost, from the act to the frame that shows it. Loaded only when Rust injected `__ATLAS_BENCH__` (a boot trace
 * is on and `ATLAS_BENCH_PROJECTS` names folders); each time goes into the trace as `view:<name>.<round>:<ms>`.
 */
import { bootMark } from "#lib/boot.ts";
import { openPath } from "#lib/ctl.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** Rounds per view: the first one pays for the view's chunk, the others do not. */
const ROUNDS = 3;
const TIMEOUT_MS = 5000;

export interface Clock {
	now(): number;
	/** Resolves after the next frame. */
	frame(): Promise<void>;
}

const page: Clock = {
	now: () => performance.now(),
	frame: () => new Promise((r) => requestAnimationFrame(() => r())),
};

/** Ms from `act` to the frame after `shown` first holds; `null` when it never does (a number would be a lie). */
export async function timeView(
	act: () => void,
	shown: () => boolean,
	clock: Clock = page,
): Promise<number | null> {
	const start = clock.now();
	act();
	while (!shown()) {
		if (clock.now() - start > TIMEOUT_MS) return null;
		await clock.frame();
	}
	await clock.frame();
	return clock.now() - start;
}

export async function probeViews(dirs: string[]): Promise<void> {
	const ids: string[] = [];
	for (const dir of dirs) {
		const { id } = await openPath(dir);
		if (id) ids.push(id);
	}
	const record = async (name: string, round: number, act: () => void, shown: () => boolean) => {
		const ms = await timeView(act, shown);
		if (ms !== null) bootMark(`view:${name}.${round}:${ms.toFixed(1)}`);
	};
	const select = (id: string) => () => {
		store.selected = id;
		ws.view = "worktree";
		ws.select(id);
	};
	const has = (selector: string) => () => !!document.querySelector(selector);
	for (let i = 0; i < ROUNDS; i++) {
		if (ids.length > 1) {
			const to = ids[i % 2]!;
			await record("project", i, select(to), () => ws.doc.selected === to);
		}
		await record("settings", i, () => (updates.open = true), has(".settings-dialog"));
		updates.open = false;
		await page.frame();
		await record("crew", i, () => (ws.appMode = "crew"), has(".crewmates-workspace"));
		ws.appMode = "ide";
		await page.frame();
	}
	bootMark("views:done");
}
