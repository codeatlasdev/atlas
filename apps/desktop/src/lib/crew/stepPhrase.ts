/**
 * What a crewmate is doing, in a few words, from the last step hostd recorded.
 *
 * A step is "<tool> <first string argument>" (crates/atlas-host/src/crewmates/runner.rs, from the agent's hooks), e.g.
 * "Read /…/src/app.ts" or "bash git status". The working line shows it instead of a bare "Working", like the onboarding
 * story does.
 */
import { m } from "#lib/i18n/m.ts";
import { dateTime } from "#lib/i18n/fmt.ts";
import { currentRow, pendingApprovals, type RunState } from "./runEvents.ts";

/** Last path segment; omp's hashline edits name the target "[path#TAG]", so the brackets and tag go first. */
const base = (p: string) => {
	const path = p.replace(/^\[([^#\]]*).*$/, "$1");
	return path.split("/").filter(Boolean).pop() ?? path;
};

const SHELL: [RegExp, () => string][] = [
	[
		/^(bun|npm|pnpm|yarn)\s+(run\s+)?test\b|^cargo\s+test\b|^pytest\b|^go\s+test\b|^flutter\s+test\b/,
		() => m.crew_workspace_step_running_tests(),
	],
	[
		/^(bun|npm|pnpm|yarn)\s+(install|add|i)\b|^cargo\s+(add|fetch)\b|^pip\s+install\b/,
		() => m.crew_workspace_step_installing_dependencies(),
	],
	[
		/^(cargo\s+(build|check)|bun\s+run\s+build|npm\s+run\s+build|tsc\b|svelte-check\b)/,
		() => m.crew_workspace_step_building(),
	],
	[/^gh\b/, () => m.crew_workspace_step_github()],
	[/^git\b/, () => m.crew_workspace_step_git()],
];

export function stepPhrase(step: string | undefined): string {
	const s = (step ?? "").trim();
	if (!s) return m.crew_chat_header_working();
	const space = s.indexOf(" ");
	const tool = (space < 0 ? s : s.slice(0, space)).toLowerCase();
	const arg = space < 0 ? "" : s.slice(space + 1).trim();

	switch (tool) {
		case "read":
			return arg ? m.crew_workspace_step_reading_file({ file: base(arg) }) : m.crew_workspace_step_reading();
		case "edit":
		case "multiedit":
			return arg ? m.crew_workspace_step_editing_file({ file: base(arg) }) : m.crew_workspace_step_editing();
		case "write":
			return arg ? m.crew_workspace_step_writing_file({ file: base(arg) }) : m.crew_workspace_step_writing();
		case "grep":
			return arg ? m.crew_workspace_step_searching_for({ query: arg }) : m.crew_workspace_step_searching();
		case "glob":
			return m.crew_workspace_step_looking_for_files();
		case "websearch":
		case "webfetch":
		case "web_search":
		case "web_fetch":
			return m.crew_workspace_step_web_searching();
		case "task":
		case "dispatch":
			return m.crew_workspace_step_delegating();
		// The engines' plan tools (claude, opencode, codex, omp): the checklist above the work is what they fill.
		case "todowrite":
		case "update_plan":
		case "todo":
			return m.crew_workspace_step_updating_plan();
		case "bash":
		case "shell":
		case "exec": {
			// "cd apps/store && bun test": the folder change is not what it is doing, the command after it is.
			const cmd = arg.replace(/^cd\s+\S+\s*(&&|;)\s*/, "");
			for (const [re, phrase] of SHELL) if (re.test(cmd)) return phrase();
			const program = cmd.split(/\s+/)[0];
			return program
				? m.crew_workspace_step_running_program({ program: base(program) })
				: m.crew_workspace_step_running_command();
		}
	}
	// Unknown tools (MCP and the like): the last segment of the id, as words.
	const name = tool.split("__").pop()!.replace(/[_-]+/g, " ");
	return m.crew_workspace_step_using_tool({ tool: name });
}

/** How long a recorded step stays on the line of a server that sends no run events; after that the line is the one honest word. */
const STEP_HOLD_MS = 4000;

/** The working line of a task from its legacy steps (a server without run events): the latest step while fresh, else "Thinking". */
export function workingLabel(step: string | undefined, stepAt: number | undefined, now: number): string {
	if (step && stepAt !== undefined && now - stepAt < STEP_HOLD_MS) return stepPhrase(step);
	return m.crew_chat_setup_conversation_thinking();
}

/** What the working line says, and what it is about. */
export interface WorkingLine {
	label: string;
	/** When what the label names began (ms), so the line can tick its own elapsed time; absent when it names no span. */
	since?: number;
	/** The task is held on a person or on other work: nothing is moving, so the line does not animate. */
	waiting: boolean;
	/** The engine has been silent this long (seconds): hostd's watchdog said so. The line says it, with Stop and the terminal beside it. */
	stalledSecs?: number;
}

/**
 * The working line from what is really going on, by priority: a call held for the person's OK, a question the crewmate
 * asked, delegated work it waits for, a provider refusal the engine waits out (`retrying`: the countdown to its next
 * attempt, or when a plan limit resets), the engine's silence (`stalled`), the tool it is in the middle of, then the phase
 * the run events say it is in: starting the engine (nothing heard yet) or thinking (between calls). A tool that runs
 * is not a silent engine, however long it takes. The project's download is `task.preparing`, shown while the task is queued. Never a word the clock picked: a server without run events (no `run`) keeps showing the latest recorded step
 * while it is fresh.
 */
export function workingLine(o: {
	run?: RunState;
	/** The tool of a call held for the person (hostd's pending approval), when it is known before the run events say it. */
	heldTool?: string;
	/** The agent's question is open (`task.ask` not yet answered). */
	asking: boolean;
	step?: string;
	stepAt?: number;
	now: number;
	/** The engine's name for a person ("omp", "Claude Code"), for "Starting omp". */
	engine?: string;
}): WorkingLine {
	const held = pendingApprovals(o.run)[0];
	if (o.heldTool !== undefined || held || (o.run?.phase === "waiting" && o.run.waitingOn === "call")) {
		const tool = toolName(o.heldTool ?? held?.tool ?? "");
		return {
			label: tool ? m.crew_live_waiting_ok({ tool }) : m.crew_live_waiting_ok_call(),
			waiting: true,
			since: held?.heldAt,
		};
	}
	if (o.asking || (o.run?.phase === "waiting" && o.run.waitingOn === "question")) {
		return { label: m.crew_live_has_question(), waiting: true };
	}
	if (o.run?.phase === "waiting" && o.run.waitingOn === "child") {
		return { label: m.crew_live_waiting_child(), waiting: true };
	}
	const retry = o.run?.retry;
	if (retry) {
		const engine = o.engine ?? "";
		if (retry.resetsAt !== undefined) {
			const time = dateTime(retry.resetsAt, { timeStyle: "short" });
			return { label: m.crew_chat_phase_usage_limit({ engine, time }), waiting: true };
		}
		const secs = Math.ceil((retry.at + retry.delayMs - o.now) / 1000);
		const { attempt, max } = retry;
		return {
			label:
				secs > 0
					? m.crew_chat_phase_retrying_in({ engine, secs, attempt, max })
					: m.crew_chat_phase_retrying({ engine, attempt, max }),
			waiting: true,
		};
	}
	const row = currentRow(o.run);
	if (o.run?.stalledSecs !== undefined && !row) {
		// hostd says a silence once; it keeps growing on the clock until the next event.
		const since = o.run.stalledSince;
		const secs = Math.max(o.run.stalledSecs, since !== undefined ? Math.floor((o.now - since) / 1000) : 0);
		const minutes = Math.max(1, Math.floor(secs / 60));
		return {
			label: m.crew_chat_phase_stalled({ engine: o.engine ?? "", minutes }),
			waiting: false,
			stalledSecs: secs,
		};
	}
	if (row) {
		return {
			label: stepPhrase(`${row.tool} ${row.summary ?? ""}`),
			since: row.startedAt || undefined,
			waiting: false,
		};
	}
	if (!o.run) return { label: workingLabel(o.step, o.stepAt, o.now), waiting: false };
	// Running, and nothing of the engine heard yet (no call, no reply, no plan, no question): it is starting.
	const r = o.run;
	const heard =
		r.rows.length > 0 ||
		r.approvals.length > 0 ||
		r.text !== undefined ||
		r.plan !== undefined ||
		r.askSeq !== undefined;
	if (!heard && o.engine) {
		return { label: m.crew_chat_phase_starting({ engine: o.engine }), waiting: false };
	}
	return { label: m.crew_chat_setup_conversation_thinking(), waiting: false };
}

/** A tool's own name for a person: the last segment of an MCP id (`mcp__atlas__capture` is `capture`). */
export function toolName(tool: string): string {
	return tool.split("__").pop()!.replace(/[_-]+/g, " ");
}

export interface StepGroup<S> {
	/** The agent's title for this stretch of work; undefined when it never set one. */
	title: string | undefined;
	steps: S[];
	/** Finished: a later group started, or the task is no longer running. */
	done: boolean;
}

/**
 * The chat's sections of a task's work: consecutive steps under the same agent title. Steps before omp's first real
 * title (it reads its memory, checks git) join that first group rather than standing untitled; steps that never got
 * one take `fallback`, the task's title (omp may set it only after its steps).
 */
export function stepGroups<S extends { group?: string }>(
	steps: S[],
	running: boolean,
	fallback?: string,
): StepGroup<S>[] {
	const groups: StepGroup<S>[] = [];
	for (const step of steps) {
		const last = groups.at(-1);
		if (last && (last.title === step.group || step.group === undefined)) last.steps.push(step);
		else if (last && last.title === undefined) ((last.title = step.group), last.steps.push(step));
		else groups.push({ title: step.group, steps: [step], done: false });
	}
	groups.forEach((g, i) => {
		g.done = !running || i < groups.length - 1;
		g.title ??= fallback;
	});
	return groups;
}
