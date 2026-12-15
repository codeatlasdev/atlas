/**
 * Owns: what saving a team of the teams dialog sends. A team's policy (rules and budget) is replaced whole by
 * `crew_policy_set`, so it is only sent when it was read and the person changed it: a policy whose read failed shows
 * empty boxes, and sending those would erase it.
 */

/** What is typed for one team. `loaded` is the policy text as hostd had it when the dialog opened; `null`: not read. */
export interface TeamDraft {
	name: string;
	mission: string;
	rules: string;
	budget: string;
	loaded: { rules: string; budget: string } | null;
}

export type TeamSavePlan =
	| { error: "json_invalid" | "json_shape" }
	| {
			change: { name?: string; mission?: string | null };
			/** `null`: leave the policy as it is. */
			policy: { rules: unknown[]; budget: Record<string, unknown> } | null;
	  };

export function planTeamSave(team: { name: string; mission?: string }, d: TeamDraft): TeamSavePlan {
	const name = d.name.trim();
	const mission = d.mission.trim();
	const change = {
		...(name !== team.name ? { name } : {}),
		...(mission !== (team.mission ?? "") ? { mission: mission || null } : {}),
	};
	const edited =
		d.loaded !== null &&
		(d.rules.trim() !== d.loaded.rules.trim() || d.budget.trim() !== d.loaded.budget.trim());
	if (!edited) return { change, policy: null };
	let rules: unknown;
	let budget: unknown;
	try {
		rules = d.rules.trim() ? JSON.parse(d.rules) : [];
		budget = d.budget.trim() ? JSON.parse(d.budget) : {};
	} catch {
		return { error: "json_invalid" };
	}
	if (!Array.isArray(rules) || budget === null || typeof budget !== "object" || Array.isArray(budget)) {
		return { error: "json_shape" };
	}
	return { change, policy: { rules, budget: budget as Record<string, unknown> } };
}
