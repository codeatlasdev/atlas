/**
 * Pure logic for the Crew Board view.
 * `boardColumns(entries, now)` maps flat task entries to the four columns,
 * sorted and filtered — testable without any DOM or Svelte.
 */
import type { Crewmate, CrewmateTask } from "#lib/crew.ts";
import type { AttentionEntry } from "#lib/crew/attention.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { m } from "#lib/i18n/m.ts";

// ─── types ────────────────────────────────────────────────────────────────────

export interface BoardEntry {
	hostKey: string;
	crewmate: Crewmate;
	task: CrewmateTask;
}

export interface BoardCard extends BoardEntry {
	/** The agent's name for the work ("STORE: Explicar scripts"); the card's heading when set. */
	title?: string;
	/** Task ended in an error. */
	failed?: boolean;
	/** Task was cancelled by the user. */
	cancelled?: boolean;
}

export type ColumnId = "queued" | "working" | "needs_you" | "done";

export interface BoardColumn {
	id: ColumnId;
	label: string;
	cards: BoardCard[];
}
// ─── filter options ───────────────────────────────────────────────────────────

/**
 * What the crew servers say needs a person (`crew_attention`): the one meaning of "Needs you" on every screen. A server
 * that does not list it (`covers` false) is judged by the task's own state, as before the list existed.
 */
export interface BoardAttention {
	covers(hostKey: string): boolean;
	has(hostKey: string, crewmateId: string, taskId: string): boolean;
}

/** What each server's attention list holds, as the store keeps it (`crew.attention`): the input of [`attentionOf`]. */
export type AttentionByHost = Record<string, { entries: AttentionEntry[] } | undefined>;

/** The [`BoardAttention`] of what the store holds; a server whose list was never read is not covered. */
export function attentionOf(by: AttentionByHost): BoardAttention {
	return {
		covers: (hostKey) => by[hostKey] !== undefined,
		has: (hostKey, crewmateId, taskId) =>
			by[hostKey]?.entries.some((e) => e.crewmateId === crewmateId && e.taskId === taskId && e.ready !== 0) ??
			false,
	};
}

/** The entry of the attention list for a task (the first when it has more than one: a held call and a question). */
export function entryFor(
	by: AttentionByHost,
	hostKey: string,
	crewmateId: string,
	taskId: string,
): AttentionEntry | undefined {
	return by[hostKey]?.entries.find((e) => e.crewmateId === crewmateId && e.taskId === taskId);
}

export interface BoardFilterOptions {
	/** Which tasks are under Needs you; omitted: the tasks' own states decide. */
	attention?: BoardAttention;
	/** Only show cards from these crewmates (`crewmateKey(hostKey, crewmateId)`). Empty set = show all. */
	crewmates?: Set<string>;
	/** 'chat' = desktop/mobile only; 'auto' = non-chat only; 'all' / omitted = no filter. */
	source?: "all" | "chat" | "auto";
	/** Case-insensitive substring match on card heading (title ?? prompt). */
	query?: string;
	/** How many days back to show in Done. 1 = calendar today (default); 7 = rolling 7 days. */
	doneDays?: 1 | 7;
}

// ─── helpers ──────────────────────────────────────────────────────────────────

/** True when `ts` (ms) falls within the same calendar day as `now` (local time). */
function isToday(ts: number, now: number): boolean {
	const d = new Date(ts);
	const n = new Date(now);
	return d.getFullYear() === n.getFullYear() && d.getMonth() === n.getMonth() && d.getDate() === n.getDate();
}

/** True when `ts` is within the last `days` × 24 h from `now` (rolling window). */
function isWithinDays(ts: number, now: number, days: number): boolean {
	return now - ts <= days * 24 * 60 * 60 * 1000;
}

/** The timestamp to use for "when did this task end" — prefer finished_at over ts. */
function endTs(task: CrewmateTask): number {
	return task.finished_at ?? task.ts;
}

/**
 * True when the task did something besides read the crewmate's own `memory.md`, which every task opens with
 * (`read /var/lib/atlas-cm/<id>/memory.md`): a question about the project was answered by reading it, "oi" was not.
 * A crewmate that never names its work and leaves nothing to review (omp answering "explain how shop is laid out") is
 * only told apart from conversation by this.
 */
function ranTools(task: CrewmateTask): boolean {
	return task.steps?.some((s) => !/(^|[\s\\/])memory\.md$/.test(s.text.trim())) === true;
}

// ─── boardColumns ─────────────────────────────────────────────────────────────

/**
 * Partition `entries` into the four board columns and sort each:
 *   Queued    — oldest first (lowest ts)
 *   Working   — longest-running first (lowest started_at / ts)
 *   Needs you — oldest first (lowest ts)
 *   Done      — newest first (highest finished_at / ts); calendar today by default
 *
 * A card is a task, not a message: the work the agent names itself (`title`), one card per crewmate and title holding the
 * latest message about it. A finished chat message the agent never named ("oi") is conversation and stays off, unless it
 * left something to review, ran tools on the project or the attention list holds it; an unnamed one still in flight, or one an automation started,
 * is shown under its prompt.
 * Needs you is what `opts.attention` lists (failed tasks, questions, held calls, parked cards). A server that does not list
 * it: a running task whose crewmate has `pending_approval`, and a parked or unknown task, go there instead of Working.
 * failed / cancelled tasks go to Done with a flag; pre-window entries are dropped.
 *
 * `opts.crewmates`     — only show cards from these crewmates (`crewmateKey(hostKey, crewmateId)`); empty set = all.
 * `opts.source`   — 'chat' = desktop/mobile; 'auto' = non-chat; 'all'/omitted = no filter.
 * `opts.query`    — case-insensitive substring on card heading (title ?? prompt).
 * `opts.doneDays` — 1 = calendar today (default); 7 = rolling 7-day window.
 */
export function boardColumns(entries: BoardEntry[], now: number, opts?: BoardFilterOptions): BoardColumn[] {
	const { crewmates: crewmateFilter, source: sourceFilter, query, doneDays = 1, attention } = opts ?? {};
	const q = query?.toLowerCase();

	// ── pre-dedup entry filters ──────────────────────────────────────────────
	let filtered = entries;
	if (crewmateFilter && crewmateFilter.size > 0) {
		filtered = filtered.filter((e) => crewmateFilter.has(crewmateKey(e.hostKey, e.crewmate.id)));
	}
	if (sourceFilter === "chat") {
		filtered = filtered.filter((e) => e.task.source === "desktop" || e.task.source === "mobile");
	} else if (sourceFilter === "auto") {
		filtered = filtered.filter((e) => e.task.source !== "desktop" && e.task.source !== "mobile");
	}

	const queued: BoardCard[] = [];
	const working: BoardCard[] = [];
	const needsYou: BoardCard[] = [];
	const done: BoardCard[] = [];

	// ── deduplication ────────────────────────────────────────────────────────
	const latest = new Map<string, BoardCard>();
	for (const e of filtered) {
		const { task } = e;
		const title = task.title?.trim();
		if (!title) {
			const isChat = task.source === "desktop" || task.source === "mobile";
			const finished = task.state === "done" || task.state === "failed" || task.state === "cancelled";
			// Conversation, unless it left something to review (a branch, files, a PR), read or ran something in the project
			// (work a crewmate that never names it still did) or the attention list holds it (a failure, a question).
			const work =
				task.review !== undefined ||
				ranTools(task) ||
				attention?.has(e.hostKey, e.crewmate.id, task.id) === true;
			if (isChat && finished && !work) continue;
			latest.set(`${crewmateKey(e.hostKey, e.crewmate.id)}\u0000#${task.id}`, e);
			continue;
		}
		const key = `${crewmateKey(e.hostKey, e.crewmate.id)}\u0000${title}`;
		const prev = latest.get(key);
		if (!prev || task.ts >= prev.task.ts) latest.set(key, { ...e, title });
	}

	// ── column assignment ────────────────────────────────────────────────────
	for (const e of latest.values()) {
		const { task, crewmate } = e;

		// query filter runs post-dedup so it matches the resolved title
		if (q && !((e as BoardCard).title ?? task.prompt).toLowerCase().includes(q)) continue;

		const inDoneWindow =
			doneDays === 1 ? isToday(endTs(task), now) : isWithinDays(endTs(task), now, doneDays);

		// The attention list is the one meaning of "Needs you" (strip, view, Org): a task it holds is here whatever its
		// state, a failed one included; a task it does not hold is not, even when its crewmate has a pending approval.
		const listed = attention?.covers(e.hostKey) === true;
		if (listed && attention!.has(e.hostKey, crewmate.id, task.id)) {
			needsYou.push(task.state === "failed" ? { ...e, failed: true } : e);
			continue;
		}

		switch (task.state) {
			case "queued":
				queued.push(e);
				break;

			case "running":
				if (crewmate.pending_approval && !listed) {
					needsYou.push(e);
				} else {
					working.push(e);
				}
				break;

			// A state a newer crew server added: shown under Needs you, which says "Update Atlas to see this".
			case "waiting_action":
			case "unknown":
				needsYou.push(e);
				break;

			case "done":
				if (inDoneWindow) done.push(e);
				break;

			case "failed":
				if (inDoneWindow) done.push({ ...e, failed: true });
				break;

			case "cancelled":
				if (inDoneWindow) done.push({ ...e, cancelled: true });
				break;
		}
	}

	queued.sort((a, b) => a.task.ts - b.task.ts);
	working.sort((a, b) => (a.task.started_at ?? a.task.ts) - (b.task.started_at ?? b.task.ts));
	needsYou.sort((a, b) => a.task.ts - b.task.ts);
	done.sort((a, b) => endTs(b.task) - endTs(a.task));

	return [
		{ id: "queued", label: m.crew_workspace_board_queued(), cards: queued },
		{ id: "working", label: m.crew_chat_header_working(), cards: working },
		{ id: "needs_you", label: m.crew_chat_header_needs_you(), cards: needsYou },
		{ id: "done", label: m.crew_workspace_board_column_done(), cards: done },
	];
}
