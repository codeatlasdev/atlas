/**
 * The plan readings of each crew server (#1267), as last read. Small on purpose: the sidebar's rows read it at startup; the
 * calls and the words are in `plan.ts`, loaded with the screens that show them.
 */
import type { PlanReading } from "./plan.ts";

/** The share of a window a crewmate's row warns at; hostd's one report uses the same. */
export const PLAN_HIGH = 90;

export const plans = $state<{ by: Record<string, PlanReading[]> }>({ by: {} });

/** The fullest window, at [`PLAN_HIGH`] or more, of the account `crewmateId`'s next task runs on; 0 below it. */
export function planHigh(hostKey: string, crewmateId: string): number {
	const mine = plans.by[hostKey]?.find((r) => r.crewmates.includes(crewmateId));
	const top = Math.max(0, ...(mine?.windows.map((w) => w.used_pct) ?? []));
	return top >= PLAN_HIGH ? top : 0;
}
