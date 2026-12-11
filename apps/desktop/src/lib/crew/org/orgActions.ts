/**
 * The organization commands of the desktop (#698): teams, a crewmate's team, manager and charter, a group's mission,
 * a team's policy and the delegation pairs an edge does not imply. Kept out of the crew store so the startup bundle does
 * not carry them: only the organization screens, loaded lazily, import this. Each change re-reads the server's lists
 * (`crew.refreshHost`); a refusal rejects with hostd's coded error.
 */
import { hostCall } from "#lib/host.ts";
import {
	parseTeamPolicy,
	type DelegationDirection,
	type OrgChange,
	type TeamPolicyView,
} from "#lib/crew/org.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** The `host` routing arg of `hostCall`: omitted for the local daemon. */
const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/** Run one hostd command of server `hostKey` and re-read that server's lists. */
async function change(hostKey: string, cmd: string, args: Record<string, unknown>): Promise<void> {
	await hostCall(cmd, { ...route(hostKey), ...args });
	await crew.refreshHost(hostKey);
}

export const createTeam = (hostKey: string, group: string, name: string, mission?: string) =>
	change(hostKey, "team_create", { group, name, ...(mission ? { mission } : {}) });

/** Rename a team and/or change its mission (`null` takes it off). */
export const updateTeam = (hostKey: string, id: string, patch: { name?: string; mission?: string | null }) =>
	change(hostKey, "team_update", { id, ...patch });

/** Delete a team with no members (`crew.team.not_empty` otherwise). */
export const deleteTeam = (hostKey: string, id: string) => change(hostKey, "team_delete", { id });

/** Change where a crewmate sits: only the keys given change, `null` takes one off. */
export const setCrewmateOrg = (hostKey: string, id: string, patch: OrgChange) =>
	change(hostKey, "crewmate_org_set", { id, ...patch });

/** A group's mission (`group_update`); `""` takes it off. */
export const setGroupMission = (hostKey: string, id: string, mission: string) =>
	change(hostKey, "group_update", { id, mission });

/** A team's own policy file as stored: its rules and its budget (`{}` when it has none). */
export async function teamPolicy(
	hostKey: string,
	id: string,
): Promise<{ rules: unknown[]; budget: Record<string, unknown> }> {
	const r = await hostCall<{ rules?: unknown[]; budget?: Record<string, unknown> }>("crew_policy_get", {
		...route(hostKey),
		scope: "team",
		id,
	});
	return { rules: r.rules ?? [], budget: r.budget ?? {} };
}

/** Replace a team's rules and budget (`{}` takes the budget off); hostd checks them whole and refuses a bad one. */
export const setTeamPolicy = (
	hostKey: string,
	id: string,
	rules: unknown[],
	budget: Record<string, unknown>,
) => change(hostKey, "crew_policy_set", { scope: "team", id, rules, budget });

/** The policy of the team crewmate `id` is in (`crew_policy_get` of the crewmate), `undefined` for none. */
export async function teamPolicyOf(hostKey: string, id: string): Promise<TeamPolicyView | undefined> {
	const r = await hostCall<{ team?: unknown }>("crew_policy_get", {
		...route(hostKey),
		scope: "crewmate",
		id,
	});
	return parseTeamPolicy(r.team);
}

/**
 * The owner's explicit step from an edge to a delegation rule: `allow` pairs from this crewmate to its reports or to its
 * manager, in the crew's policy. Resolves with the ids of the rules written (none when they were all there already).
 */
export async function allowDelegation(
	hostKey: string,
	id: string,
	to: DelegationDirection,
): Promise<string[]> {
	const r = await hostCall<{ rules?: string[] }>("crewmate_org_allow_delegation", {
		...route(hostKey),
		id,
		to,
	});
	return r.rules ?? [];
}
