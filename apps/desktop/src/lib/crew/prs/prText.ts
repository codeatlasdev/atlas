/** Owns: the words of why a pull request was not merged. One static `m.*` call per phrase. */
import { m } from "#lib/i18n/m.ts";

export function blockedText(code: string, detail: string): string {
	switch (code) {
		case "moved":
			return m.crew_prs_blocked_moved();
		case "checks_failed":
			return m.crew_prs_blocked_checks_failed({ detail });
		case "checks_pending":
			return m.crew_prs_blocked_checks_pending();
		case "conflicts":
			return m.crew_prs_blocked_conflicts({ detail });
		case "review_required":
			return m.crew_prs_blocked_review_required();
		case "draft":
			return m.crew_prs_blocked_draft();
		case "gate_failed":
			return m.crew_prs_blocked_gate_failed();
		case "behind":
			return m.crew_prs_blocked_behind({ detail });
		case "computing":
			return m.crew_prs_blocked_computing();
		case "stacked":
			return m.crew_prs_blocked_stacked({ detail });
		case "retargeted":
			return m.crew_prs_blocked_retargeted({ detail });
		case "unreachable":
			return m.crew_prs_blocked_unreachable();
		case "closed":
			return m.crew_prs_blocked_closed();
		default:
			return m.crew_prs_blocked_other({ detail: detail || code });
	}
}
