/**
 * Owns: the one ordered list of what a crewmate did and said for a task: tool rows (placed by the number of the event
 * that opened them), answered approvals (by the number of the event that held them) and every streamed message (by the
 * `after_seq` it began at), with consecutive reads and searches folded into one row. Pure (no Svelte, no stores).
 */
import { toolName } from "#lib/crew/stepPhrase.ts";
import type { ApprovalEntry, RunState, ToolRow, ToolStatus } from "#lib/crew/runEvents.ts";
import type { TaskText } from "#lib/crew/streamText.ts";

export type TimelineItem =
	| { kind: "text"; id: string; text: string; /** Still being written. */ open: boolean }
	| { kind: "tools"; rows: ToolRow[] }
	| { kind: "approval"; entry: ApprovalEntry };

interface Placed {
	/** Where it stands: events by their number, a message half a step after the event it follows. */
	at: number;
	order: number;
	item: TimelineItem;
}

/**
 * Everything the run and the streamed reply hold, in the order it happened. A message with no known place (one read back
 * with `crew_text_since`, which does not say) stands after everything placed, in the order it was heard. `settled`: no
 * message is open any more.
 */
export function buildTimeline(
	run: RunState | undefined,
	text: TaskText | undefined,
	settled = false,
): TimelineItem[] {
	const placed: Placed[] = [];
	let order = 0;
	for (const row of run?.rows ?? []) {
		placed.push({ at: row.seq ?? 0, order: order++, item: { kind: "tools", rows: [row] } });
	}
	for (const entry of run?.approvals ?? []) {
		if (entry.decision === undefined) continue;
		placed.push({ at: entry.seq, order: order++, item: { kind: "approval", entry } });
	}
	const heard = text?.messages.filter((m) => m.text !== "") ?? [];
	heard.forEach((m, i) => {
		const open = !settled && !m.ended && i === heard.length - 1;
		placed.push({
			at: m.afterSeq === undefined ? Number.POSITIVE_INFINITY : m.afterSeq + 0.5,
			order: order++,
			item: { kind: "text", id: m.id, text: m.text, open },
		});
	});
	placed.sort((a, b) => (a.at === b.at ? a.order - b.order : a.at < b.at ? -1 : 1));

	const out: TimelineItem[] = [];
	for (const { item } of placed) {
		const last = out.at(-1);
		if (item.kind === "tools" && last?.kind === "tools") last.rows.push(...item.rows);
		else out.push(item);
	}
	return out;
}

/** What a tool call is, for folding: reads and searches are the many small looks a crewmate takes. */
export type StepClass = "read" | "search";

export function classOf(tool: string): StepClass | undefined {
	switch (tool.toLowerCase()) {
		case "read":
		case "notebookread":
			return "read";
		case "grep":
		case "glob":
			return "search";
		default:
			return undefined;
	}
}

/** One line of the list: a call, or two or more reads (or searches) in a row. */
export type StepLine =
	{ kind: "row"; row: ToolRow } | { kind: "fold"; class: StepClass; rows: ToolRow[]; status: ToolStatus };

/**
 * Consecutive reads become one line, and consecutive searches another; a write, a command or any other tool stays a line of
 * its own, and so does a single read. A fold is `running` while any of its calls runs and `failed` when any failed.
 */
export function stepLines(rows: ToolRow[]): StepLine[] {
	const out: StepLine[] = [];
	for (const row of rows) {
		const cls = classOf(row.tool);
		const last = out.at(-1);
		if (cls && last?.kind === "row" && classOf(last.row.tool) === cls) {
			out[out.length - 1] = { kind: "fold", class: cls, rows: [last.row, row], status: "ok" };
		} else if (cls && last?.kind === "fold" && last.class === cls) {
			last.rows.push(row);
		} else out.push({ kind: "row", row });
	}
	for (const line of out) {
		if (line.kind === "fold") {
			line.status = line.rows.some((r) => r.status === "running")
				? "running"
				: line.rows.some((r) => r.status === "failed")
					? "failed"
					: "ok";
		}
	}
	return out;
}

/** The distinct tools a task used, most used first: the first `max` names and how many more there are. */
export function toolsUsed(rows: ToolRow[], max = 3): { names: string[]; more: number } {
	const count = new Map<string, number>();
	for (const r of rows) {
		const name = toolName(r.tool);
		count.set(name, (count.get(name) ?? 0) + 1);
	}
	const names = [...count.entries()].sort((a, b) => b[1] - a[1]).map(([n]) => n);
	return { names: names.slice(0, max), more: Math.max(0, names.length - max) };
}

/** The pull request a result names: the review's own link, else the first GitHub pull request URL in the reply. */
export function prLink(result: string | undefined, reviewUrl?: string): string | undefined {
	if (reviewUrl) return reviewUrl;
	return /https:\/\/github\.com\/[\w.-]+\/[\w.-]+\/pull\/\d+/.exec(result ?? "")?.[0];
}
