/**
 * Where new work of a project runs. The same project on another computer is another project (`ProjectView.computer`);
 * what is chosen is remembered per project and is never replaced by this computer on its own: a computer that cannot
 * take the work stays chosen and says why.
 */
import type { ProjectView } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";
import type { Computer } from "./types.ts";
import { shownLink, sinceWords } from "./view.ts";

type Place = Pick<ProjectView, "id" | "name" | "computer" | "remote" | "parent">;

/** What the person chose before, kept in the settings. */
export interface Remembered {
	/** `choiceKey` → computer id. */
	computer: Record<string, string>;
	/** `sameKey` → the project there that the person said is the same, for repositories with no origin. */
	same: Record<string, string>;
}

/** The computer a project is on; a project that names none is here. */
export const computerOf = (p: Pick<ProjectView, "computer">, computers: readonly Computer[]) =>
	computers.find((c) => (p.computer ? c.id === p.computer : c.here));

/** The key the choice is remembered under: the project, its linked worktrees included. */
export const choiceKey = (p: Place) => p.parent ?? p.id;

export const sameKey = (from: Place, computer: string) => `${choiceKey(from)}|${computer}`;

export interface RunChoice {
	computer: Computer;
	/** The project there; absent when it has none yet. */
	project?: Place;
	/** A project there with the same name and no origin to prove it: the person says it once. */
	suggestion?: Place;
	/** Why it cannot be chosen; absent when it can. */
	blocked?: string;
}

export interface RunOn {
	/** Only with more than one computer is there a question. */
	shown: boolean;
	choices: RunChoice[];
	/** The computer the work goes to; undefined when the remembered one is gone and the person has to choose. */
	chosen?: RunChoice;
}

export function runOn(
	projectId: string,
	projects: readonly Place[],
	computers: readonly Computer[],
	remembered: Remembered = { computer: {}, same: {} },
	now: number,
): RunOn {
	const from = projects.find((p) => p.id === projectId);
	if (!from || computers.length < 2) return { shown: false, choices: [] };
	const own = computerOf(from, computers);
	// A linked worktree is matched as its project.
	const root = projects.find((p) => p.id === from.parent) ?? from;
	const roots = projects.filter((p) => !p.parent);
	const choices: RunChoice[] = computers.map((computer) => {
		const there = roots.filter((p) => computerOf(p, computers)?.id === computer.id);
		let project: Place | undefined;
		let suggestion: Place | undefined;
		if (own?.id === computer.id) project = from;
		else if (root.remote) project = there.find((p) => p.remote === root.remote);
		else {
			project = there.find((p) => p.id === remembered.same[sameKey(from, computer.id)]);
			if (!project) suggestion = there.find((p) => !p.remote && p.name === root.name);
		}
		return { computer, project, suggestion, ...blockedBy(computer, project, suggestion, now) };
	});
	// Somebody looking at a copy on another computer is there: new work stays with it.
	const wanted = own && !own.here ? own.id : (remembered.computer[choiceKey(from)] ?? own?.id);
	return { shown: true, choices, chosen: choices.find((c) => c.computer.id === wanted) };
}

function blockedBy(
	c: Computer,
	project: Place | undefined,
	suggestion: Place | undefined,
	now: number,
): { blocked?: string } {
	switch (shownLink(c, now)) {
		case "away":
			return {
				blocked:
					c.since === undefined
						? m.computers_state_away()
						: m.computers_state_away_since({ time: sinceWords(c.since, now) }),
			};
		case "connecting":
			return { blocked: m.computers_state_connecting() };
		case "update_needed":
			return { blocked: m.computers_state_update_needed() };
	}
	if (project) return {};
	return { blocked: suggestion ? m.computers_run_not_confirmed() : m.computers_run_no_project() };
}

/** Why work cannot start now, in a sentence; undefined when it can. */
export function cannotStart(r: RunOn): string | undefined {
	if (!r.shown) return undefined;
	if (!r.chosen) return m.computers_run_gone();
	const { blocked, computer } = r.chosen;
	return blocked && m.computers_run_blocked({ name: computer.name, why: blocked });
}
