/**
 * Owns: the questions asked beside the turn (`/btw`), as hostd says them (`chat_aside`): each push is one whole, and the
 * last one is true. Pure.
 */
export interface Aside {
	id: string;
	/** The first question of its exchange. */
	topic: string;
	question: string;
	answer: string;
	state: "waiting" | "running" | "done" | "failed" | "stopped";
	/** Why it failed, when somebody said. */
	why?: string;
	asked_ms: number;
}

export const unfinished = (a: Aside): boolean => a.state === "waiting" || a.state === "running";

/** `list` with `next` in the place of the one of its id, else at the end. */
export function placed(list: readonly Aside[], next: Aside): Aside[] {
	const at = list.findIndex((a) => a.id === next.id);
	return at < 0 ? [...list, next] : list.with(at, next);
}

/** The exchanges, oldest first. One that got no answer and was asked again is shown once. */
export function exchanges(list: readonly Aside[]): Aside[][] {
	const by = Map.groupBy(list, (a) => a.topic);
	return [...by.values()].map((all) =>
		all.filter((a, i) => unfinished(a) || a.state === "done" || all[i + 1]?.question !== a.question),
	);
}
