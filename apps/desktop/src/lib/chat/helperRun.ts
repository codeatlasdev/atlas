/** Owns: a helper's own run as one turn of a thread, read out of the turn that started it. Pure. */
import type { ChildItem, Item } from "./model.ts";
import type { TurnData } from "./rows.ts";
import type { Phase } from "./wire.ts";

export interface HelperRun {
	child: ChildItem;
	turn: TurnData;
	/** The helpers started beside it, itself included. */
	beside: ChildItem[];
	/** Nothing of its own was heard yet. */
	quiet: boolean;
}

/** `by`: who gave it the task, and its engine. */
export function helperRun(
	turns: readonly TurnData[],
	id: string,
	by: string,
	engine?: string,
): HelperRun | undefined {
	for (const { turn } of turns) {
		const child = turn?.items.find((i): i is ChildItem => i.kind === "child" && i.id === id);
		if (!turn || !child) continue;
		// Its own work, and that of the helpers it started, under their own rows.
		const under = new Set([id]);
		const items: Item[] = [];
		for (const item of turn.items) {
			if (item === child || !item.parent || !under.has(item.parent)) continue;
			if (item.kind === "child") under.add(item.id);
			const { parent, ...own } = item;
			items.push(parent === id ? (own as Item) : item);
		}
		const { state } = child;
		const phase: Phase =
			state === "done" || state === "failed" || state === "cancelled"
				? state
				: // The turn is over and nobody said how the helper ended.
					turn.phase === "done" || turn.phase === "failed" || turn.phase === "cancelled"
					? turn.phase
					: "running";
		// Each may have come of a call of its own: what they share is that no other helper started them.
		const kids = turn.items.filter((i): i is ChildItem => i.kind === "child" && i.childKind === "subagent");
		const startedBy = (c: ChildItem) => kids.find((k) => k.id === c.parent)?.id;
		const task = child.brief || child.title;
		// Another helper may have written it.
		const parent = startedBy(child);
		const from = {
			kind: "parent" as const,
			name: kids.find((k) => k.id === parent)?.name ?? by,
			...(engine ? { engine } : {}),
		};
		return {
			child,
			beside: kids.filter((c) => startedBy(c) === startedBy(child)),
			// What the person said to it is not the helper being heard.
			quiet: items.every((i) => i.kind === "said") && !child.result,
			turn: {
				input: {
					id,
					...(task ? { sent: { text: task, from } } : {}),
					...(state !== "failed" && child.result ? { reply: child.result } : {}),
					...(state === "failed" && child.result ? { error: { title: child.result } } : {}),
				},
				turn: {
					id,
					seq: 0,
					gen: 0,
					held: [],
					items,
					phase,
					startedAt: child.startedAt,
					...(child.endedAt ? { endedAt: child.endedAt } : {}),
				},
			},
		};
	}
	return undefined;
}
