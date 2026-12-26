/**
 * The boundary between hostd's wire shapes and the UI's: hostd sends unix seconds, every timestamp the UI holds is
 * milliseconds. The store calls these once per response so no component ever sees seconds.
 */
import { dedupeBy, joinDistinct } from "#lib/dedupe.ts";
import { parseOrg } from "#lib/crew/org.ts";
import type { Crewmate, CrewmateTask, TaskAction, AskOption } from "#lib/crew.ts";

const toMs = (secs: number | undefined) => (secs != null ? secs * 1000 : secs);

/**
 * What a newer crew server may send that this build has never seen (#680): a task or crewmate state, a card kind. The
 * app maps each to `unknown`, which every screen shows as "Update Atlas to see this", never throwing and never
 * dropping the item. Triggers are not mapped: the list is sent back whole on save, so an unknown trigger stays raw and
 * the screens call `describeTrigger`, which says the same words.
 */
const TASK_STATES = new Set(["queued", "running", "done", "failed", "cancelled", "waiting_action"]);
const CREWMATE_STATES = new Set(["idle", "working", "needs_you"]);
const CREWMATE_STATUSES = new Set(["active", "paused", "archived"]);
const ACTION_KINDS = new Set([
	"connect_github",
	"provide_secret",
	"input",
	"choose",
	"sign_in_engine",
	"add_trigger",
	"refused",
	"prove_ui",
	"uncertain_call",
	"unattended_engine",
	"dropped",
	"budget",
	"engine_limit",
	"delegation",
	"approval",
]);

const knownState = <S extends string>(known: Set<string>, state: S): S | "unknown" =>
	known.has(state) ? state : "unknown";

/** The action with its lists unique: the cards key them by their text or id, and an agent writes some of them. */
function knownAction(a: TaskAction): TaskAction {
	if (!ACTION_KINDS.has(a.kind)) return { kind: "unknown" };
	switch (a.kind) {
		case "choose":
			return { ...a, options: dedupeBy(a.options) };
		case "refused":
			return { ...a, reasons: dedupeBy(a.reasons) };
		case "uncertain_call":
			return { ...a, calls: dedupeBy(a.calls, (c) => c.call_id) };
		case "engine_limit":
			return { ...a, accounts: dedupeBy(a.accounts, (x) => x.id) };
		default:
			return a;
	}
}

/**
 * One button per key: the answer is sent by key, so two options sharing one answer the same thing and become one
 * that shows every title and subtitle it was given. hostd renames such keys itself; this covers an older server.
 */
const askOptions = (options: AskOption[]): AskOption[] =>
	dedupeBy(
		options,
		(o) => o.key,
		(a, b) => ({
			key: a.key,
			title: joinDistinct(a.title, b.title, " / "),
			...(a.subtitle || b.subtitle
				? { subtitle: joinDistinct(a.subtitle ?? "", b.subtitle ?? "", " / ") }
				: {}),
		}),
	);

/** The review with one row per changed file and per capture: the card and its gallery key by them. */
const knownReview = (r: NonNullable<CrewmateTask["review"]>): NonNullable<CrewmateTask["review"]> => ({
	...r,
	...(r.files ? { files: dedupeBy(r.files, (f) => f.path) } : {}),
	...(r.captures ? { captures: dedupeBy(r.captures, (c) => c.name) } : {}),
});

/** A task with `ts`, `started_at`, `finished_at` and every step's `ts` in milliseconds. */
export function normalizeTask(t: CrewmateTask): CrewmateTask {
	return {
		...t,
		state: knownState(TASK_STATES, t.state),
		...(t.action ? { action: knownAction(t.action) } : {}),
		...(t.ask ? { ask: { ...t.ask, options: askOptions(t.ask.options) } } : {}),
		ts: t.ts * 1000,
		started_at: toMs(t.started_at),
		finished_at: toMs(t.finished_at),
		steps: t.steps?.map((s) => ({ ...s, ts: s.ts * 1000 })),
		...(t.review ? { review: knownReview(t.review) } : {}),
		...(t.needs ? { needs: dedupeBy(t.needs, (n) => `${n.kind}${n.what}`) } : {}),
	};
}

/** How far along a task is: of two rows of one task, the later moment is the newer read of it. */
const readAt = (t: CrewmateTask) => t.finished_at ?? t.started_at ?? t.ts;

/** The tasks of a reply, normalised, one row per id (the views key by it): of two that differ, the one further along. */
export const parseTasks = (tasks: CrewmateTask[]): CrewmateTask[] =>
	dedupeBy(
		tasks.map(normalizeTask),
		(t) => t.id,
		(a, b) => (readAt(b) > readAt(a) ? b : a),
	);

/**
 * A crewmate with `last.ts` in milliseconds, and its `state` as it really is.
 *
 * hostd's `state` is the one answer ("needs_you" for a tool approval or a task parked on any card), and is used as
 * sent. A crew server before #524 (the report ran 1.5.0-alpha.24) says "working" for a crewmate that is parked on a
 * card, because its runner is held: its `waiting_task` (alpha.26 and later) or a `last` task that is itself
 * `waiting_action` still tell it. Older servers that send neither (and whose parked task is hidden behind newer
 * queued ones) cannot be told from here: the chat of the selected crewmate reads its tasks (`withParkedTask`).
 */
export function normalizeCrewmate(c: Crewmate): Crewmate {
	const parked = c.waiting_task != null || c.last?.state === "waiting_action";
	const state = knownState(CREWMATE_STATES, c.state);
	const out: Crewmate = { ...c, state: state === "working" && parked ? "needs_you" : state };
	// Absent stays absent (an older crew server: active, see `statusOf`); a value this build does not know is `unknown`.
	if (c.status != null) out.status = knownState(CREWMATE_STATUSES, c.status);
	// Where it sits (#698): read tolerantly, a key of an unexpected type is dropped.
	const org = parseOrg(c.org);
	if (org) out.org = org;
	else delete out.org;
	if (c.triggers) out.triggers = dedupeBy(c.triggers, (t) => t.id);
	if (c.waiting_task) out.waiting_task = { ...c.waiting_task, action: knownAction(c.waiting_task.action) };
	if (c.last) {
		out.last = { ...c.last, state: knownState(TASK_STATES, c.last.state), ts: c.last.ts * 1000 };
		if (c.last.finished_at != null) out.last.finished_at = c.last.finished_at * 1000;
	}
	return out;
}

/** `c` as `needs_you` when one of its `tasks` (already loaded for the open chat) is parked on a card. */
export function withParkedTask(c: Crewmate, tasks: CrewmateTask[]): Crewmate {
	const parked = tasks.some((t) => t.state === "waiting_action" && t.action);
	return c.state === "working" && parked ? { ...c, state: "needs_you" } : c;
}

/**
 * `c` without the running task its loaded `tasks` already show as ended (done, failed or cancelled), and idle when
 * nothing is queued behind it. The thread reads the task and the crewmate list is read after it, so for a moment
 * (after Stop) the header said "Working" over a finished task's review card; the header follows the task.
 */
export function withSettledTask(c: Crewmate, tasks: CrewmateTask[]): Crewmate {
	const running = c.running_task;
	if (!running) return c;
	const t = tasks.find((x) => x.id === running.id);
	if (!t || (t.state !== "done" && t.state !== "failed" && t.state !== "cancelled")) return c;
	const { running_task: _ended, ...rest } = c;
	return { ...rest, state: c.state === "working" && c.queued === 0 ? "idle" : c.state };
}
