/**
 * Owns: the name and reason of a rule that held a call, as a person reads them. hostd sends its own English; a rule it
 * ships (`default.*`, a prefix no owner's rule can take) is worded here in the app's language by its id, a rule the owner
 * wrote is shown as he wrote it.
 */
import { upperFirst } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

export interface RuleWords {
	label: string;
	reason?: string;
}

/** Functions, so nothing is read before the language is known. */
const SHIPPED: Record<string, () => RuleWords> = {
	"default.destructive": () => ({
		label: m.crew_rules_destructive_label(),
		reason: m.crew_rules_destructive_reason(),
	}),
	"default.git-push-protected": () => ({
		label: m.crew_rules_git_push_protected_label(),
		reason: m.crew_rules_git_push_protected_reason(),
	}),
	"default.pr-merge": () => ({
		label: m.crew_rules_pr_merge_label(),
		reason: m.crew_rules_pr_merge_reason(),
	}),
	"default.pr-merge-unreadable": () => ({
		label: m.crew_rules_pr_merge_unreadable_label(),
		reason: m.crew_rules_pr_merge_unreadable_reason(),
	}),
	"default.secret-stranger": () => ({
		label: m.crew_rules_secret_stranger_label(),
		reason: m.crew_rules_secret_stranger_reason(),
	}),
	"default.stdin-interpreter": () => ({
		label: m.crew_rules_stdin_interpreter_label(),
		reason: m.crew_rules_stdin_interpreter_reason(),
	}),
	"default.nested-engine": () => ({
		label: m.crew_rules_nested_engine_label(),
		reason: m.crew_rules_nested_engine_reason(),
	}),
};

export function ruleText(rule: { id: string; label?: string; reason?: string }): RuleWords {
	// One rule per package runner (`default.pr-merge-bun`, …), all with the words of the merge rule.
	const id = rule.id.replace(/^(default\.pr-merge)-(?:bun|npm|pnpm|yarn)$/, "$1");
	const shipped = SHIPPED[id]?.();
	if (!shipped) return { label: rule.label || rule.id, reason: rule.reason };
	// A shipped reason is a clause that starts a line of its own on the card.
	return { label: shipped.label, reason: shipped.reason && upperFirst(shipped.reason) };
}
