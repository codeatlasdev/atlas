/**
 * Owns: the pull requests of a `merge_ready` entry and of a watch (hostd's `crew::merge_ready`, #1236, #1247) as the desktop
 * reads and presses them. Pure (no Svelte): `call` is the host command runner, so tests give it a fake.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";
import type { HostRun } from "#lib/crew/board/attentionActions.ts";

export interface ReadyPr {
	url: string;
	repo: string;
	number: number;
	title: string;
	/** The head commit the person is shown: what a press sends. */
	head: string;
	crewmateId: string;
	crewmateName: string;
	taskId: string;
	gate: "passed" | "failed" | "none";
	/** Check runs that passed, when all did. */
	checks?: number;
	canMerge: boolean;
	blocker?: { code: string; detail: string };
}

export type MergeState =
	| { state: "queued" | "merging" | "merged" | "enqueued" }
	| { state: "blocked"; code: string; detail: string };

const str = (v: unknown): string => (typeof v === "string" ? v : "");

export function parsePrs(raw: unknown): ReadyPr[] {
	if (!Array.isArray(raw)) return [];
	return dedupeBy(raw as Record<string, unknown>[], (p) => str(p.url)).map((p) => {
		const checks = p.checks as { ran?: unknown } | undefined;
		const blocker = p.blocker as { code?: unknown; detail?: unknown } | undefined;
		return {
			url: str(p.url),
			repo: str(p.repo),
			number: typeof p.number === "number" ? p.number : 0,
			title: str(p.title),
			head: str(p.head),
			crewmateId: str(p.crewmate_id),
			crewmateName: str(p.crewmate_name),
			taskId: str(p.task_id),
			gate: p.gate === "passed" || p.gate === "failed" ? p.gate : "none",
			...(typeof checks?.ran === "number" ? { checks: checks.ran } : {}),
			canMerge: p.can_merge === true,
			...(blocker ? { blocker: { code: str(blocker.code), detail: str(blocker.detail) } } : {}),
		};
	});
}

/** The pull requests a press would merge now. */
export const mergeable = (prs: ReadyPr[]): ReadyPr[] => prs.filter((p) => p.canMerge && !p.blocker);

/**
 * Merge `prs` one at a time in the order given, saying where each is: one press per call, so a row shows its own progress and
 * one that is blocked does not stop the next (the server refuses the one stacked on it). Returns how many went in.
 */
export async function mergeInOrder(
	hostKey: string,
	prs: ReadyPr[],
	on: (url: string, state: MergeState) => void,
	call: HostRun = hostCall,
): Promise<number> {
	for (const p of prs) on(p.url, { state: "queued" });
	let merged = 0;
	for (const p of prs) {
		on(p.url, { state: "merging" });
		try {
			const reply = (await call("crew_prs_merge", {
				...(hostKey ? { host: hostKey } : {}),
				prs: [{ url: p.url, head: p.head }],
				dry_run: false,
			})) as { results?: { outcome?: string; code?: string; detail?: string }[] };
			const r = reply.results?.[0];
			if (r?.outcome === "merged" || r?.outcome === "queued") {
				merged += 1;
				on(p.url, { state: r.outcome === "merged" ? "merged" : "enqueued" });
			} else on(p.url, { state: "blocked", code: str(r?.code), detail: str(r?.detail) });
		} catch (e) {
			on(p.url, { state: "blocked", code: "error", detail: e instanceof Error ? e.message : String(e) });
		}
	}
	return merged;
}

/** The watch of one pull request among a crewmate's triggers. */
export function watchOf(
	triggers: { kind: { type: string; repo?: string; pr?: number } }[] | undefined,
	repo: string,
	number: number,
) {
	return triggers?.find(
		(t) =>
			t.kind.type === "github" && t.kind.pr === number && t.kind.repo?.toLowerCase() === repo.toLowerCase(),
	);
}

/** `https://github.com/o/r/pull/7` as its repository and number. */
export function prOfUrl(url: string): { repo: string; number: number } | null {
	const found = /^https:\/\/github\.com\/([^/]+\/[^/]+)\/pull\/(\d+)$/.exec(url);
	return found ? { repo: found[1]!, number: Number(found[2]) } : null;
}
