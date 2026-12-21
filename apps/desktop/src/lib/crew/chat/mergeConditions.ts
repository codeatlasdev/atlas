/**
 * The conditions of a policy rule that held a merge and did not hold (#1325), in the user's language. hostd sends each
 * as `{condition, code, args, why}`: the card words it from `code` and `args`, and `why` (English, for the audit and
 * `--json`) is never shown.
 */
import { list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

export interface FailedCondition {
	condition: string;
	code?: string;
	args?: Record<string, unknown>;
	why: string;
}

const s = (v: unknown): string => (typeof v === "string" ? v : String(v ?? ""));

/** What did not hold, in words. A code this build does not know (a newer hostd) falls back to hostd's own sentence. */
export function conditionDetail(f: FailedCondition): string {
	const a = f.args ?? {};
	switch (f.code) {
		case "task_untrusted":
			return m.crew_merge_hold_task_untrusted();
		case "merge_admin":
			return m.crew_merge_hold_merge_admin();
		case "merge_auto":
			return m.crew_merge_hold_merge_auto();
		case "merge_graphql":
			return m.crew_merge_hold_merge_graphql();
		case "merge_unreadable":
			return m.crew_merge_hold_merge_unreadable();
		case "pr_unreadable":
			return m.crew_merge_hold_pr_unreadable({ reason: s(a.reason) });
		case "pr_no_head":
			return m.crew_merge_hold_pr_no_head();
		case "pr_not_open":
			return m.crew_merge_hold_pr_not_open({ state: s(a.state) });
		case "pr_head_moved":
			return m.crew_merge_hold_pr_head_moved({ said: s(a.said), head: s(a.head) });
		case "checks_not_green":
			return m.crew_merge_hold_checks_not_green({
				failing: list(Array.isArray(a.failing) ? a.failing.map(s) : []),
			});
		case "checks_pending":
			return m.crew_merge_hold_checks_pending();
		case "review_self":
			return m.crew_merge_hold_review_self({ crewmate: s(a.crewmate) });
		case "review_missing":
			return m.crew_merge_hold_review_missing({ crewmate: s(a.crewmate) });
		case "review_by_author":
			return m.crew_merge_hold_review_by_author({ crewmate: s(a.crewmate) });
		case "review_not_approved":
			return m.crew_merge_hold_review_not_approved({ crewmate: s(a.crewmate) });
		case "review_on_old_head":
			return m.crew_merge_hold_review_on_old_head({ crewmate: s(a.crewmate), head: s(a.head) });
		case "label_missing":
			return m.crew_merge_hold_label_missing({ label: s(a.label) });
		case "path_changed":
			return m.crew_merge_hold_path_changed({ path: s(a.path) });
		case "path_changed_more":
			return m.crew_merge_hold_path_changed_more({ count: Number(a.count) || 0 });
		default:
			return f.why;
	}
}

/** One line per condition that did not hold, across every rule that held the call. */
export function failedConditionLines(conditions: { failed?: FailedCondition[] }[] | undefined): string[] {
	return (conditions ?? [])
		.flatMap((c) => c.failed ?? [])
		.map((f) => m.crew_merge_hold_condition_failed({ condition: f.condition, detail: conditionDetail(f) }));
}
