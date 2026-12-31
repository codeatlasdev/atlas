/**
 * What happens in each project right now, for its icon: the ring says its agents, the dot its services. A project is its
 * main checkout and its worktrees together.
 */
import type { ProjectView } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";
import { health } from "#lib/stores/health.ts";
import type { OpenAgent } from "#lib/stores/openAgents.ts";
import type { Live } from "#lib/stores/projects.svelte.ts";

export interface Doing {
	/** Agents that wait for the person, and agents at work. */
	waiting: number;
	working: number;
	/** Something ended in it while the person was elsewhere. */
	unread: boolean;
	/** The worst of its stacks that run. */
	services: ReturnType<typeof health>;
}

export type Ring = "waiting" | "working" | "done";

const WORST = ["off", "ok", "warn", "fail"] as const;

/** By repo id. A project where nothing happens has no entry. */
export function doingOf(
	projects: readonly ProjectView[],
	live: Record<string, Pick<Live, "services" | "mode"> | undefined>,
	agents: readonly Pick<OpenAgent, "repoId" | "state">[],
	unread: (worktreeId: string) => boolean,
): Map<string, Doing> {
	const out = new Map<string, Doing>();
	const of = (repo: string) => {
		let d = out.get(repo);
		if (!d) out.set(repo, (d = { waiting: 0, working: 0, unread: false, services: "off" }));
		return d;
	};
	for (const p of projects) {
		const repo = p.parent ?? p.id;
		const now = live[p.id];
		const h = health(p, now);
		// It runs and has not said what yet (the app just opened): nothing to show, not "starting".
		if (h !== "off" && (now?.services.length || now?.mode != null)) {
			const d = of(repo);
			if (WORST.indexOf(h) > WORST.indexOf(d.services)) d.services = h;
		}
		if (unread(p.id)) of(repo).unread = true;
	}
	for (const a of agents) {
		if (a.state === "working") of(a.repoId).working++;
		else if (a.state === "waiting" || a.state === "blocked") of(a.repoId).waiting++;
	}
	return out;
}

/** One ring: who waits for the person comes before who works, and both before what is over. */
export const ringOf = (d: Doing | undefined): Ring | undefined =>
	!d ? undefined : d.waiting ? "waiting" : d.working ? "working" : d.unread ? "done" : undefined;

/** The same in words: the name line of the strip, and what a screen reader says of the icon. */
export function doingWords(d: Doing | undefined): string[] {
	if (!d) return [];
	return [
		d.waiting && m.shell_chrome_doing_waiting({ count: d.waiting }),
		d.working && m.shell_chrome_doing_working({ count: d.working }),
		!d.waiting && !d.working && d.unread && m.shell_chrome_doing_done(),
		d.services === "fail"
			? m.shell_chrome_doing_failed()
			: d.services === "warn"
				? m.shell_chrome_doing_starting()
				: d.services === "ok" && m.shell_chrome_doing_up(),
	].filter((w) => w !== false && w !== 0);
}
