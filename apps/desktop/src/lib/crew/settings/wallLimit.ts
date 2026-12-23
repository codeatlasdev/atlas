/**
 * Owns: the time limit per task as the owner changes it. A crewmate is bound by the lowest `wall_minutes_per_task` of the
 * crew's, its team's and its own policy (`crew::budget`), so raising it means raising every file that is lower than the
 * new value; lowering it needs the crewmate's own file only. Through `crew_policy_get`/`crew_policy_set` (owner only),
 * each section written back as it was read with that one field changed. No Svelte.
 */
import { hostCall } from "#lib/host.ts";

export interface Section {
	scope: "crew" | "team" | "crewmate";
	id?: string;
	budget: Record<string, unknown>;
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});
const limitOf = (s: Section): number | undefined =>
	typeof s.budget.wall_minutes_per_task === "number" ? s.budget.wall_minutes_per_task : undefined;
const budgetOf = (v: unknown): Record<string, unknown> =>
	v && typeof v === "object" ? (v as Record<string, unknown>) : {};

/** The three files that can set the limit of `crewmateId`. Rejects with hostd's reason (only the owner reads them). */
export async function loadSections(hostKey: string, crewmateId: string): Promise<Section[]> {
	const [crew, own] = await Promise.all([
		hostCall<{ budget?: unknown }>("crew_policy_get", { ...route(hostKey), scope: "crew" }),
		hostCall<{ budget?: unknown; team?: { id: string; budget?: unknown } | null }>("crew_policy_get", {
			...route(hostKey),
			scope: "crewmate",
			id: crewmateId,
		}),
	]);
	return [
		{ scope: "crew", budget: budgetOf(crew.budget) },
		...(own.team ? [{ scope: "team" as const, id: own.team.id, budget: budgetOf(own.team.budget) }] : []),
		{ scope: "crewmate", id: crewmateId, budget: budgetOf(own.budget) },
	];
}

/** The sections to write so that `minutes` is what binds the crewmate. */
export function writesFor(sections: Section[], minutes: number): Section[] {
	const lower = sections.filter((s) => (limitOf(s) ?? Infinity) < minutes);
	const current = Math.min(...sections.map((s) => limitOf(s) ?? Infinity));
	const targets = minutes < current ? sections.filter((s) => s.scope === "crewmate") : lower;
	return targets.map((s) => ({ ...s, budget: { ...s.budget, wall_minutes_per_task: minutes } }));
}

export async function saveSections(hostKey: string, writes: Section[]): Promise<void> {
	for (const { scope, id, budget } of writes)
		await hostCall("crew_policy_set", { ...route(hostKey), scope, ...(id ? { id } : {}), budget });
}
