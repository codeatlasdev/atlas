/** Owns: how the agent's live checklist reads (counts, the item it is on). Pure (no Svelte, no stores). */
import type { PlanItem } from "#lib/crew/runEvents.ts";

export interface PlanView {
	items: PlanItem[];
	done: number;
	total: number;
	/** The item the agent is on: the first `active` one, else the first still pending while work remains; its index. */
	current: number | undefined;
}

/** The checklist to pin, or `undefined` when the agent has none (or cleared it). */
export function planView(plan: PlanItem[] | undefined): PlanView | undefined {
	if (!plan || plan.length === 0) return undefined;
	const done = plan.filter((i) => i.status === "done").length;
	const active = plan.findIndex((i) => i.status === "active");
	const current =
		active >= 0 ? active : done < plan.length ? plan.findIndex((i) => i.status === "pending") : undefined;
	return { items: plan, done, total: plan.length, current };
}
