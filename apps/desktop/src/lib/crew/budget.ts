/** Budgets that stop work (#692): the words and the one command the desktop sends. Pure, apart from `raiseForToday`. */
import { BUILTIN_AGENTS } from "#lib/agentRegistry.ts";
import type { BudgetLimit, CrewmateTask } from "#lib/crew.ts";
import { withCommandId } from "#lib/crew/commandId.ts";
import { hostCall } from "#lib/host.ts";
import { formatNumber, list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

/** hostd's stable names of a task it ended for its budget (`Task.error_code`). */
export const WALL_TIME = "crew.budget.wall_time";
export const STOPPED = "crew.budget.stopped";
/** hostd's code for a task that ended while every engine account of its crewmate was at its plan limit (`crew/engine_accounts`, #1266). */
export const ACCOUNTS_AT_LIMIT = "crew.engine.accounts_at_limit";
/** hostd's code for a folder project an isolated crewmate cannot work in (`crew/handlers/crewmates.rs::check_folder`). */
export const FOLDER_OUTSIDE = "crew.project.folder_outside";

/** An amount of a limit, in its own unit: tokens and tasks are counts, the cost is US dollars. */
export function amount(limit: BudgetLimit | string, n: number): string {
	return limit === "usd_per_day" ? formatNumber(n, { style: "currency", currency: "USD" }) : formatNumber(n);
}

/** The title of the card of a crewmate that used up `limit`. */
export function budgetTitle(limit: BudgetLimit | string, crewmateName: string): string {
	if (limit === "usd_per_day") return m.crew_budget_card_title_usd({ crewmateName });
	if (limit === "tasks_per_day") return m.crew_budget_card_title_tasks({ crewmateName });
	return m.crew_budget_card_title_tokens({ crewmateName });
}

/** The sentence under the title: how much of the limit is used, and what happens next. */
export function budgetDetail(limit: BudgetLimit | string, used: number, max: number): string {
	const args = { used: amount(limit, used), max: amount(limit, max) };
	if (limit === "usd_per_day") return m.crew_budget_card_detail_usd(args);
	if (limit === "tasks_per_day") return m.crew_budget_card_detail_tasks(args);
	return m.crew_budget_card_detail_tokens(args);
}

/** What a failed or cancelled task says went wrong: hostd's own endings are worded here, in the app's language. */
export function taskError(t: Pick<CrewmateTask, "error" | "error_code" | "run">): string | undefined {
	const minutes = t.run?.budget?.wall_minutes;
	if (t.error_code === WALL_TIME && minutes != null) return m.crew_budget_task_wall_time({ minutes });
	if (t.error_code === STOPPED) return m.crew_budget_task_stopped();
	if (t.error_code === ACCOUNTS_AT_LIMIT) return m.crew_accounts_task_stopped();
	if (t.error_code === FOLDER_OUTSIDE) return m.crew_chat_task_folder_outside();
	return t.error;
}

/** The names of the built-in engines that record a cost in US dollars: the only ones a dollar limit can stop. */
export function usdEngineLabels(): string[] {
	return BUILTIN_AGENTS.filter((a) => a.reports_usd).map((a) => a.label);
}

/** The sentence that says which engines report a cost. */
export function usdEnginesText(): string {
	return m.crew_budget_usd_engines({ engines: list(usdEngineLabels()) });
}

/** "Raise for today" without a card: one more allowance of every daily limit that is used up. */
export function raiseForToday(hostKey: string, crewmateId: string): Promise<unknown> {
	return withCommandId(`budget-raise:${hostKey}:${crewmateId}`, (command_id) =>
		hostCall("crewmate_budget_raise", { ...(hostKey ? { host: hostKey } : {}), id: crewmateId, command_id }),
	);
}
