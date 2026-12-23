/**
 * Plan usage of a crew server (#1267): `crew_plan_usage`, the hold rule (`crew_settings_set {plan_hold_pct}`) and the words
 * for a reading. A number is only ever one hostd got from the engine: a reading without windows says why instead.
 */
import { builtinAgent } from "#lib/agentRegistry.ts";
import { route } from "#lib/crew/accounts/accounts.ts";
import { hostCall } from "#lib/host.ts";
import { dateTime, relativeTime } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { isRecord } from "#lib/viewers/rich/data.ts";
import { plans } from "./plan.svelte.ts";

export interface PlanWindow {
	name: string;
	used_pct: number;
	resets_at?: number;
	provider?: string;
}

export interface PlanReading {
	engine: string;
	account: string;
	label: string;
	crewmate?: string;
	crewmates: string[];
	state: "ok" | "stale" | "not_available";
	reason?: string;
	read_at?: number;
	windows: PlanWindow[];
}

export interface PlanReply {
	readings: PlanReading[];
	/** `null`: the hold rule is off. */
	holdPct: number | null;
}

function parseReading(r: Record<string, unknown>): PlanReading {
	const windows = (Array.isArray(r.windows) ? r.windows : []).filter(
		(w): w is PlanWindow & Record<string, unknown> =>
			isRecord(w) && typeof w.name === "string" && typeof w.used_pct === "number",
	);
	return {
		engine: String(r.engine),
		account: String(r.account),
		label: typeof r.label === "string" ? r.label : "",
		...(typeof r.crewmate === "string" ? { crewmate: r.crewmate } : {}),
		crewmates: Array.isArray(r.crewmates) ? r.crewmates.map(String) : [],
		// A state this app does not know shows no number.
		state: r.state === "ok" || r.state === "stale" ? r.state : "not_available",
		...(typeof r.reason === "string" ? { reason: r.reason } : {}),
		...(typeof r.read_at === "number" ? { read_at: r.read_at } : {}),
		windows: r.state === "ok" || r.state === "stale" ? windows : [],
	};
}

export function parsePlan(reply: unknown): PlanReply {
	const o = isRecord(reply) ? reply : {};
	return {
		readings: (Array.isArray(o.readings) ? o.readings : []).filter(isRecord).map(parseReading),
		holdPct: typeof o.hold_pct === "number" ? o.hold_pct : null,
	};
}

/** Read `hostKey`'s plans and keep them; `refresh` asks the engines again (at most once a minute each). */
export async function loadPlan(hostKey: string, refresh = false): Promise<PlanReply> {
	const reply = parsePlan(await hostCall("crew_plan_usage", { ...route(hostKey), refresh }));
	plans.by[hostKey] = reply.readings;
	return reply;
}

/** `0` turns the rule off. */
export async function setPlanHold(hostKey: string, pct: number): Promise<void> {
	await hostCall("crew_settings_set", { ...route(hostKey), plan_hold_pct: pct });
}

export function planAccount(r: PlanReading): string {
	const engine = builtinAgent(r.engine)?.label ?? r.engine;
	return r.label ? `${engine} · ${r.label}` : engine;
}

export function windowName(w: PlanWindow): string {
	const name =
		w.name === "5h"
			? m.crew_accounts_plan_window_5h()
			: w.name === "week"
				? m.crew_accounts_plan_window_week()
				: w.name === "month"
					? m.crew_accounts_plan_window_month()
					: w.name;
	return w.provider ? `${w.provider} · ${name}` : name;
}

/** When the window starts over, in this computer's zone. */
export function resetText(w: PlanWindow): string {
	return w.resets_at ? m.crew_accounts_plan_resets({ when: dateTime(w.resets_at * 1000) }) : "";
}

/** How old a stale reading is; empty for a fresh one. */
export function staleText(r: PlanReading, now = Date.now()): string {
	return r.state === "stale" && r.read_at
		? m.crew_accounts_plan_stale({ when: relativeTime(r.read_at * 1000, now) })
		: "";
}

/** Why a reading has no number (or why the one shown could not be renewed). */
export function reasonText(r: PlanReading): string {
	switch (r.reason) {
		case "not_installed":
			return m.crew_accounts_plan_reason_not_installed();
		case "signed_out":
			return m.crew_accounts_plan_reason_signed_out();
		case "no_plan":
			return m.crew_accounts_plan_reason_no_plan();
		case "unsupported":
			return m.crew_accounts_plan_reason_unsupported();
		case "unreadable":
			return m.crew_accounts_plan_reason_unreadable();
		case "failed":
			return m.crew_accounts_plan_reason_failed();
		default:
			return "";
	}
}
