/**
 * Escalation of a crew server (#1315): a card or an approval nobody answered in `after_min` minutes goes to the next
 * person of `order`, then to the owner. It is the `notify.escalation` of the crew's policy file (`crew_policy_get` /
 * `crew_policy_set`); every other field of `notify` and the rules are written back as they were read.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";

export interface Escalation {
	after_min: number;
	/** Member ids, in the order they are asked. */
	order: string[];
}

export interface Person {
	id: string;
	name: string;
	role: string;
	/** A Telegram chat or a phone tells them things. Without one an escalation passes over them (their cards stay in Needs you). */
	reachable: boolean;
}

/** The longest wait hostd accepts (`notify.escalation.after_min`), and the one a new escalation starts with. */
export const MAX_AFTER_MIN = 1440;
export const DEFAULT_AFTER_MIN = 15;

type Notify = Record<string, unknown> & { escalation?: unknown };

/** What `crew_policy_get` of the crew file says: the rules and the `notify` section, read defensively. */
export function parsePolicy(r: unknown): { rules: unknown[]; notify: Notify } {
	const o = (r ?? {}) as Record<string, unknown>;
	return {
		rules: Array.isArray(o.rules) ? o.rules : [],
		notify: o.notify && typeof o.notify === "object" ? (o.notify as Notify) : {},
	};
}

/** The escalation of a `notify` section, `null` for none (or one this desktop cannot read). */
export function escalationOf(notify: Notify): Escalation | null {
	const e = notify.escalation as Partial<Escalation> | undefined;
	if (!e || typeof e.after_min !== "number") return null;
	return {
		after_min: e.after_min,
		order: Array.isArray(e.order) ? dedupeBy(e.order.filter((x) => typeof x === "string")) : [],
	};
}

/** `notify` with `escalation` set (`null` takes it off): the other fields are untouched. */
export function withEscalation(notify: Notify, escalation: Escalation | null): Notify {
	const { escalation: _was, ...rest } = notify;
	return escalation ? { ...rest, escalation } : rest;
}

/** The members an escalation can name: a person who can answer (not a viewer) and is not the owner, who is always last. */
export function askable(members: Person[]): Person[] {
	return members.filter((m) => m.id !== "owner" && m.role !== "viewer");
}

/** Whether `channels` of a member (`{telegram, push}` counts) names anything that can tell them. */
function reached(channels: unknown): boolean {
	const c = (channels ?? {}) as Record<string, unknown>;
	return Number(c.telegram) > 0 || Number(c.push) > 0;
}

/** The people of the server (`member_list`), read defensively. */
export function parsePeople(r: unknown): Person[] {
	const list = ((r ?? {}) as { members?: unknown }).members;
	if (!Array.isArray(list)) return [];
	return dedupeBy(
		list
			.map((m) => m as Record<string, unknown>)
			.filter((m) => typeof m.id === "string" && typeof m.name === "string")
			.map((m) => ({
				id: m.id as string,
				name: m.name as string,
				role: String(m.role ?? ""),
				reachable: reached(m.channels),
			})),
		(m) => (m as { id?: unknown } | null)?.id,
	);
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/**
 * What the row shows: the escalation, who is on the server, whether the caller is the owner (a member reads the wait and
 * cannot change it), and whether the people could be read (a server from before #1357 lets only the owner list them).
 */
export async function loadEscalation(
	hostKey: string,
): Promise<{ escalation: Escalation | null; people: Person[]; owner: boolean; peopleKnown: boolean }> {
	const [policy, prefs, people] = await Promise.all([
		hostCall("crew_policy_get", { ...route(hostKey), scope: "crew" }),
		hostCall("member_prefs", route(hostKey)),
		hostCall("member_list", route(hostKey)).then(
			(r) => r,
			() => null,
		),
	]);
	return {
		escalation: escalationOf(parsePolicy(policy).notify),
		people: parsePeople(people),
		owner: parsePrefs(prefs).owner,
		peopleKnown: people !== null,
	};
}

/** Store `escalation` (`null`: none), keeping the rest of the file as it is now. */
export async function saveEscalation(hostKey: string, escalation: Escalation | null): Promise<void> {
	const { rules, notify } = parsePolicy(
		await hostCall("crew_policy_get", { ...route(hostKey), scope: "crew" }),
	);
	await hostCall("crew_policy_set", {
		...route(hostKey),
		scope: "crew",
		rules,
		notify: withEscalation(notify, escalation),
	});
}

// ─── a member's own notification settings (`member_prefs`) ───────────────────────────────────────────────────────────

export interface QuietHours {
	from: string;
	to: string;
	tz?: string;
}

export interface Prefs {
	owner: boolean;
	notify: Record<string, unknown>;
	quiet: QuietHours | null;
}

/** The default hours when a member turns quiet hours on. */
export const DEFAULT_QUIET: QuietHours = { from: "22:00", to: "07:00" };

/** The `member_prefs` reply, read defensively: the owner's settings are the server's, so there is nothing to show. */
export function parsePrefs(r: unknown): Prefs {
	const o = (r ?? {}) as Record<string, unknown>;
	const notify = o.notify && typeof o.notify === "object" ? (o.notify as Record<string, unknown>) : {};
	const q = notify.quiet_hours as Partial<QuietHours> | undefined;
	const quiet = q && typeof q.from === "string" && typeof q.to === "string" ? (q as QuietHours) : null;
	return { owner: o.owner !== false, notify, quiet };
}

/** `notify` of a member with `quiet_hours` set (`null` takes them off), every other field as it was. */
export function withQuiet(
	notify: Record<string, unknown>,
	quiet: QuietHours | null,
): Record<string, unknown> {
	const { quiet_hours: _was, ...rest } = notify;
	return quiet ? { ...rest, quiet_hours: quiet } : rest;
}

export async function loadPrefs(hostKey: string): Promise<Prefs> {
	return parsePrefs(await hostCall("member_prefs", route(hostKey)));
}

/** Store the caller's own `notify` (an empty one goes back to the server's). */
export async function savePrefs(hostKey: string, notify: Record<string, unknown>): Promise<Prefs> {
	return parsePrefs(
		await hostCall("member_prefs_set", {
			...route(hostKey),
			notify: Object.keys(notify).length ? notify : null,
		}),
	);
}
