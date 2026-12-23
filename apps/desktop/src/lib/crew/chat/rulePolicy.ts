/** Owns: finding a policy rule by id in the files the owner can write, and writing that file back. No Svelte. */
import { hostCall } from "#lib/host.ts";

export interface Found {
	scope: "crew" | "team" | "crewmate";
	id?: string;
	rules: Record<string, unknown>[];
	index: number;
}

interface File {
	rules?: Record<string, unknown>[];
	team?: { id: string; rules?: Record<string, unknown>[] } | null;
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/** The narrowest file first; `null`: none of the three has it (shipped, a project's or the repository's). */
export async function findRule(hostKey: string, crewmateId: string, ruleId: string): Promise<Found | null> {
	const [crew, own] = await Promise.all([
		hostCall<File>("crew_policy_get", { ...route(hostKey), scope: "crew" }),
		hostCall<File>("crew_policy_get", { ...route(hostKey), scope: "crewmate", id: crewmateId }),
	]);
	const files: Omit<Found, "index">[] = [
		{ scope: "crewmate", id: crewmateId, rules: own.rules ?? [] },
		...(own.team ? [{ scope: "team" as const, id: own.team.id, rules: own.team.rules ?? [] }] : []),
		{ scope: "crew", rules: crew.rules ?? [] },
	];
	for (const f of files) {
		const index = f.rules.findIndex((r) => r.id === ruleId);
		if (index >= 0) return { ...f, index };
	}
	return null;
}

/** Store the file with `rule` in place of the one found (`null`: without it). hostd checks it and says why not. */
export async function saveRule(hostKey: string, found: Found, rule: unknown): Promise<void> {
	const { scope, id, rules, index } = found;
	const next = [...rules.slice(0, index), ...(rule ? [rule] : []), ...rules.slice(index + 1)];
	await hostCall("crew_policy_set", { ...route(hostKey), scope, ...(id ? { id } : {}), rules: next });
}
