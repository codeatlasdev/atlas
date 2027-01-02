/** Owns: the one live row of a turn that is not over. Pure. */
import type { ApprovalItem, ChildItem, ToolItem, Turn } from "./model.ts";
import { nativeOf } from "./tools.ts";
import { alive, isSettled, type Live, type TurnInput, type ViewOptions } from "./view.ts";
import type { Phase } from "./wire.ts";

/** Exactly one, by priority (T2). */
export function liveOf(
	turn: Turn | undefined,
	input: TurnInput,
	phase: Phase | undefined,
	o: ViewOptions,
): Live | undefined {
	if (phase === undefined || isSettled(phase)) return undefined;
	// The trust card says it; a second line about the same wait says nothing.
	if (input.trust) return undefined;
	const items = turn?.items ?? [];
	if (o.offline) return { kind: "offline" };
	const held = items.findLast((i) => i.kind === "approval" && i.decision === undefined) as
		ApprovalItem | undefined;
	if (held) return { kind: "needs", what: "approval", since: held.heldAt };
	const on = turn?.waitingOn ?? (phase === "waiting" ? input.waiting : undefined);
	const question = items.findLast((i) => i.kind === "question" && i.open);
	if (on === "question" || (input.ask && !input.ask.answer))
		return {
			kind: "needs",
			what: "question",
			...(question?.kind === "question" ? { since: question.at } : {}),
		};
	if (on === "card" || on === "call") return { kind: "needs", what: on === "card" ? "card" : "approval" };
	if (input.stopping) return { kind: "stopping" };
	if ((input.stage?.code === "checking_engine" || input.sent?.state === "sending") && input.engine)
		return { kind: "starting", engine: input.engine };
	if (input.stage) return { kind: "waiting", ...input.stage };
	if (phase === "queued") return { kind: "waiting", code: "queued" };
	// The helpers of this turn still at it; background work is not waited for.
	const helpers = items.filter(
		(i): i is ChildItem => i.kind === "child" && i.childKind !== "background" && alive(i),
	);
	const who = helpers.map((c) => c.name);
	if (on === "child") return { kind: "waiting", code: "child", since: turn?.at, who };
	const retry = turn?.retry;
	if (retry)
		return {
			kind: "retrying",
			why: retry.why,
			attempt: retry.attempt,
			max: retry.max,
			retryAt: retry.at + retry.delayMs,
			...(retry.resetsAt === undefined ? {} : { resetsAt: retry.resetsAt }),
		};
	if (turn?.compactingSince !== undefined) return { kind: "compacting", since: turn.compactingSince };
	const running = items.filter((i) => i.kind === "tool" && i.status === "running" && !i.parent) as ToolItem[];
	const call = running.at(-1);
	// Waiting is said by what it waits for, where this turn knows it.
	if (call && nativeOf(call)?.what === "waited") {
		const waited = items.filter((i): i is ChildItem => i.kind === "child" && alive(i));
		if (waited.length)
			return {
				kind: "waiting",
				code: "child",
				since: call.startedAt,
				who: waited.map((c) => (c.childKind === "background" ? c.title || c.name : c.name)),
			};
	}
	if (call) return { kind: "call", call, calls: running.reverse(), since: call.startedAt };
	const said = items.findLast((i) => !i.parent && i.kind !== "picture");
	if (said?.kind === "message" && !said.settled) return { kind: "writing" };
	if (turn?.stalledSince !== undefined)
		return {
			kind: "silent",
			since: turn.stalledSince,
			...(input.engine ? { engine: input.engine } : {}),
		};
	const by = input.engine ? { engine: input.engine } : {};
	if (items.some((i) => i.kind === "reasoning" && !i.done))
		return { kind: "thinking", since: turn?.at, ...by };
	// Nothing of its own to say while a helper of this turn works.
	if (who.length) return { kind: "waiting", code: "child", who };
	// Nothing of the engine heard yet.
	if (input.engine && !items.length && turn?.reply === undefined)
		return { kind: "starting", engine: input.engine };
	return { kind: "working", since: turn?.at, ...by };
}
