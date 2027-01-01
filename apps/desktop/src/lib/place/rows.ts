/**
 * Owns: the rows of a project's page, one per piece of work, whoever does it and wherever. Pure: the page hands in the
 * open agents and the crewmates of the project with their tasks.
 */
import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
import type { OpenAgent } from "#lib/stores/openAgents.ts";
import type { FeedEntry } from "#lib/stores/workspaceTypes.ts";

export interface Mate {
	hostKey: string;
	hostName: string;
	crewmate: Crewmate;
	/** Its tasks, when they were read. */
	tasks: CrewmateTask[];
}

export type Row =
	| { kind: "agent"; id: string; agent: OpenAgent; title: string; line: string; since: number }
	| { kind: "session"; id: string; entry: FeedEntry; title: string; line: string; since: number }
	| { kind: "crew"; id: string; mate: Mate; taskId?: string; title: string; line: string; since: number };

export interface Rows {
	/** Mine first, then the crew; the newest of each on top. */
	working: Row[];
	/** What the crew was doing when its server was last heard. */
	away: Row[];
	/** Queued crew tasks, in the order they run. */
	next: Row[];
	/** What ended today, and my agents that finished. */
	done: Row[];
}

const newest = (a: Row, b: Row) => b.since - a.since;
const firstLine = (s: string) => s.trim().split("\n", 1)[0] ?? "";

export function projectRows(
	agents: readonly OpenAgent[],
	past: readonly FeedEntry[],
	mates: readonly Mate[],
	today: number,
	step: (mate: Mate) => string,
	/** Whether its server does not answer. */
	off: (mate: Mate) => boolean = () => false,
): Rows {
	const mine = (state: OpenAgent["state"]): Row[] =>
		agents
			.filter((a) => a.state === state)
			.map((a) => ({ kind: "agent", id: a.tab.id, agent: a, title: a.name, line: a.said, since: a.since }));
	const theirs: Row[] = [];
	const away: Row[] = [];
	const next: Row[] = [];
	const done: Row[] = [];
	for (const mate of mates) {
		const c = mate.crewmate;
		const id = `${mate.hostKey}\0${c.id}`;
		const running = mate.tasks.find((t) => t.id === c.running_task?.id);
		// A crewmate that asks something is in "waiting for you", not here.
		if (c.running_task && c.state === "working")
			(off(mate) ? away : theirs).push({
				kind: "crew",
				id,
				mate,
				taskId: c.running_task.id,
				title: firstLine(running?.prompt ?? "") || c.role || c.name,
				line: step(mate),
				since: running?.started_at ?? 0,
			});
		for (const t of mate.tasks) {
			const row: Row = {
				kind: "crew",
				id: `${id}\0${t.id}`,
				mate,
				taskId: t.id,
				title: firstLine(t.prompt),
				line: "",
				since: t.finished_at ?? t.ts,
			};
			if (t.state === "queued") next.push(row);
			else if (t.state === "done" && t.outcome !== "quiet" && row.since >= today) done.push(row);
		}
	}
	const sessions: Row[] = past
		.filter((e) => e.ts >= today && e.state === "done")
		.map((e) => ({
			kind: "session",
			id: `${e.tabId}\0${e.ts}`,
			entry: e,
			title: firstLine(e.text ?? ""),
			line: "",
			since: e.ts,
		}));
	return {
		working: [...mine("working").sort(newest), ...theirs.sort(newest)],
		away: away.sort(newest),
		next: next.sort((a, b) => a.since - b.since),
		done: [...mine("done"), ...sessions, ...done].sort(newest),
	};
}
