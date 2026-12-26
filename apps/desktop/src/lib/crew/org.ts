/**
 * Organization inside a crew group (#698) as the desktop reads it: a group's mission and teams, and where a crewmate
 * sits (`org`: its team, who it reports to, its charter). Pure (no Tauri, no Svelte): the contract tests feed these
 * parsers the fixture hostd's own serializer wrote (`apps/desktop/src/__fixtures__/crew_org.json`,
 * `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::org`).
 *
 * Structure is by id and decided by hostd: a `team` or `reports_to` that does not resolve here is shown as unplaced,
 * never dropped, and nothing in this file grants anything (`reports_to` is no delegation rule).
 */
import { dedupeBy } from "#lib/dedupe.ts";

/** The capability a crew server reports in `info.caps` when it has teams, charters and `reports_to`. */
export const ORG_CAP = "crew_org";

/** Whether a crew server's `info` reply says it has teams and a place for every crewmate. */
export function hasOrg(info: unknown): boolean {
	const caps = (info as { caps?: unknown } | null)?.caps;
	return Array.isArray(caps) && caps.includes(ORG_CAP);
}

/** The longest text hostd keeps (a mission), and the other bounds its commands enforce: the editors stop typing there. */
export const MAX_MISSION = 500;
export const MAX_ESCALATION = 1000;
export const MAX_TEAM_NAME = 40;

/** What a crewmate is for, written by the owner. Rendered into its prompt; never a permission. */
export interface Charter {
	mission?: string;
	/** Path globs it owns: advisory (a routing input), not a rule. */
	owns: string[];
	/** When to stop and ask, and whom. */
	escalation?: string;
}

/** Where a crewmate sits, as `crewmate_list` says it (hostd validated it: a dangling reference is absent). */
export interface Org {
	team?: string;
	reports_to?: string;
	charter?: Charter;
}

/** What a team's policy holds, as counts (the rules are `crew_policy_get`'s). */
export interface TeamPolicy {
	rules: number;
	budget: boolean;
	/** The team's policy file cannot be read: every call of its members waits for the owner. */
	error?: string;
}

/** A team of one group, as `group_list` says it. */
export interface CrewTeam {
	id: string;
	name: string;
	mission?: string;
	/** Ids of its crewmates. */
	members: string[];
	policy: TeamPolicy;
}

const str = (v: unknown): string | undefined => (typeof v === "string" && v !== "" ? v : undefined);
const strings = (v: unknown): string[] =>
	Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];

/** A charter as hostd wrote it; `undefined` when there is none or it holds nothing. A key of an unexpected type is dropped. */
export function parseCharter(v: unknown): Charter | undefined {
	if (v === null || typeof v !== "object") return undefined;
	const o = v as Record<string, unknown>;
	const charter: Charter = { owns: strings(o.owns) };
	const mission = str(o.mission);
	const escalation = str(o.escalation);
	if (mission) charter.mission = mission;
	if (escalation) charter.escalation = escalation;
	return charter.mission || charter.escalation || charter.owns.length ? charter : undefined;
}

/** The `org` of a listed crewmate; `undefined` for one that has none (and on a server that does not send it). */
export function parseOrg(v: unknown): Org | undefined {
	if (v === null || typeof v !== "object") return undefined;
	const o = v as Record<string, unknown>;
	const org: Org = {};
	const team = str(o.team);
	const reportsTo = str(o.reports_to);
	const charter = parseCharter(o.charter);
	if (team) org.team = team;
	if (reportsTo) org.reports_to = reportsTo;
	if (charter) org.charter = charter;
	return Object.keys(org).length ? org : undefined;
}

/** The teams of a `group_list` entry. An entry without an id or a name is skipped; the rest is read tolerantly. */
export function parseTeams(v: unknown): CrewTeam[] {
	if (!Array.isArray(v)) return [];
	const out: CrewTeam[] = [];
	for (const t of v) {
		const o = (t ?? {}) as Record<string, unknown>;
		const id = str(o.id);
		if (!id || typeof o.name !== "string") continue;
		const p = (o.policy ?? {}) as Record<string, unknown>;
		const team: CrewTeam = {
			id,
			name: o.name,
			members: strings(o.members),
			policy: {
				rules: typeof p.rules === "number" ? p.rules : 0,
				budget: p.budget === true,
				...(str(p.error) ? { error: str(p.error) } : {}),
			},
		};
		const mission = str(o.mission);
		if (mission) team.mission = mission;
		out.push(team);
	}
	return dedupeBy(out, (t) => t.id);
}

/** The policy of the team a crewmate is in, as its settings show it (`crew_policy_get` of the crewmate, `team`). */
export interface TeamPolicyView {
	id: string;
	name: string;
	rules: { id: string; label?: string; effect: string; reason?: string }[];
	budget: Record<string, unknown>;
	error?: string;
}

/** `crew_policy_get`'s `team`: `undefined` for a crewmate in no team. */
export function parseTeamPolicy(v: unknown): TeamPolicyView | undefined {
	if (v === null || typeof v !== "object") return undefined;
	const o = v as Record<string, unknown>;
	const id = str(o.id);
	if (!id) return undefined;
	const rows = Array.isArray(o.rules)
		? o.rules.flatMap((r) => {
				const x = (r ?? {}) as Record<string, unknown>;
				const rid = str(x.id);
				return rid
					? [
							{
								id: rid,
								...(str(x.label) ? { label: str(x.label) } : {}),
								effect: str(x.effect) ?? "hold",
								...(str(x.reason) ? { reason: str(x.reason) } : {}),
							},
						]
					: [];
			})
		: [];
	const rules = dedupeBy(rows, (r) => r.id);
	const budget =
		o.budget !== null && typeof o.budget === "object" ? (o.budget as Record<string, unknown>) : {};
	return {
		id,
		name: typeof o.name === "string" ? o.name : "",
		rules,
		budget,
		...(str(o.error) ? { error: str(o.error) } : {}),
	};
}

/** Whether a team's budget section holds any limit. */
export const teamHasBudget = (t: TeamPolicyView): boolean => Object.values(t.budget).some((v) => v != null);

/** What `crewmate_org_set` takes: only the keys that change; `null` takes one off. */
export interface OrgChange {
	team?: string | null;
	reports_to?: string | null;
	charter?: { mission?: string; owns?: string[]; escalation?: string } | null;
}

/** The charter a person typed: one path per line for what it owns. An empty charter is `null` (takes it off). */
export function charterOf(mission: string, owns: string, escalation: string): OrgChange["charter"] {
	const ownList = owns
		.split("\n")
		.map((l) => l.trim())
		.filter(Boolean);
	const c: NonNullable<OrgChange["charter"]> = {};
	if (mission.trim()) c.mission = mission.trim();
	if (ownList.length) c.owns = ownList;
	if (escalation.trim()) c.escalation = escalation.trim();
	return Object.keys(c).length ? c : null;
}

/** `crewmate_org_allow_delegation`'s direction: the owner's explicit step from an edge to a delegation rule. */
export type DelegationDirection = "reports" | "manager";
