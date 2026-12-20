/**
 * Owns: the engine accounts of a crew server (#1266): reading them (`crew_engine_status`), adding an account and removing one
 * (`crew_engine_account_add`, `crew_engine_account_remove`), what state to show for one, and which accounts a crewmate
 * runs on. An account is one set of credentials of an engine that takes several (claude, codex): a subscription signed in on the
 * server, or an API key hostd checked and keeps. The default sign-in is the account `default`. No Svelte, and no key is ever
 * kept here: the one place a key is typed hands it to hostd and forgets it.
 */
import type { Crewmate } from "#lib/crew.ts";
import { hostCall } from "#lib/host.ts";
import { dateTime } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import { isRecord } from "#lib/viewers/rich/data.ts";

/** The id of the sign-in the crew user had before accounts existed. */
export const DEFAULT_ACCOUNT = "default";

export type AccountKind = "subscription" | "api_key";
export type AccountState = "signed_in" | "needs_signin" | "not_installed" | "unknown";

/** Why an account cannot carry work until `until` (unix seconds); `known`: the engine said when its plan resets. */
export interface AccountHold {
	until: number;
	known: boolean;
	code: string;
}

/** One account as `crew_engine_status` lists it. `label` is empty for the default sign-in. */
export interface EngineAccount {
	id: string;
	label: string;
	kind: AccountKind;
	default: boolean;
	state: AccountState;
	reason?: string;
	hold?: AccountHold;
}

/** The accounts of one engine that takes them. */
export interface EngineAccounts {
	engine: string;
	accounts: EngineAccount[];
}

const STATES: Record<AccountState, true> = {
	signed_in: true,
	needs_signin: true,
	not_installed: true,
	unknown: true,
};

const isState = (s: unknown): s is AccountState => typeof s === "string" && s in STATES;

/** One account of a reply; a field the server leaves out (or words in a way this app does not know) takes its quiet value. */
function parseAccount(a: Record<string, unknown>): EngineAccount {
	const hold = isRecord(a.hold) && typeof a.hold.until === "number" ? a.hold : undefined;
	return {
		id: String(a.id),
		label: typeof a.label === "string" ? a.label : "",
		kind: a.kind === "api_key" ? "api_key" : "subscription",
		default: a.default === true,
		state: isState(a.state) ? a.state : "unknown",
		...(typeof a.reason === "string" ? { reason: a.reason } : {}),
		...(hold
			? { hold: { until: Number(hold.until), known: hold.known === true, code: String(hold.code ?? "") } }
			: {}),
	};
}

/** The engines that take accounts and their accounts, from a `crew_engine_status` reply. An engine that takes one sign-in only is left out. */
export function parseAccounts(reply: unknown): EngineAccounts[] {
	if (!isRecord(reply) || !Array.isArray(reply.engines)) return [];
	const out: EngineAccounts[] = [];
	for (const e of reply.engines) {
		if (!isRecord(e) || e.accounts_supported !== true || !Array.isArray(e.accounts) || typeof e.engine !== "string") {
			continue;
		}
		out.push({ engine: e.engine, accounts: e.accounts.filter(isRecord).map(parseAccount) });
	}
	return out;
}

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/**
 * The sign-in is the crewmate's own on a server where crewmates run as their own Linux users (a crewmate not flagged
 * `hook_task_unbound`), else the crew user's: hostd refuses a per-crewmate sign-in anywhere else.
 */
function subject(c?: Pick<Crewmate, "id" | "hook_task_unbound">): Record<string, unknown> {
	return c && c.hook_task_unbound !== true ? { crewmate: c.id } : {};
}

/** What `crew_engine_status` says of accounts: the engines that take them, and whether crewmates run as their own Linux users (an account is then signed in per crewmate). */
export interface AccountsReply {
	engines: EngineAccounts[];
	isolated: boolean;
}

/** What each engine's accounts are now: runs each engine's own status command (a few seconds). */
export async function loadAccounts(
	hostKey: string,
	crewmate?: Pick<Crewmate, "id" | "hook_task_unbound">,
): Promise<AccountsReply> {
	const r = await hostCall("crew_engine_status", { ...route(hostKey), refresh: true, ...subject(crewmate) });
	return { engines: parseAccounts(r), isolated: isRecord(r) && r.isolated === true };
}

/** What one account says now (after a sign-in): its own state, nothing else is asked. */
export async function accountState(
	hostKey: string,
	engine: string,
	account: string,
	crewmate?: Pick<Crewmate, "id" | "hook_task_unbound">,
): Promise<AccountState> {
	const r = await hostCall("crew_engine_status", {
		...route(hostKey),
		refresh: true,
		engine,
		account,
		...subject(crewmate),
	});
	const row = isRecord(r) && Array.isArray(r.engines) ? r.engines[0] : undefined;
	return isRecord(row) && isState(row.state) ? row.state : "unknown";
}

/**
 * Add an account of `engine` called `label`: an API key account when `apiKey` is given (hostd asks the provider first and
 * refuses a key it does not accept, with a coded failure the app words), else a subscription account to sign in. Returns the
 * new account.
 */
export async function addAccount(
	hostKey: string,
	engine: string,
	label: string,
	apiKey?: string,
): Promise<EngineAccount> {
	const r = await hostCall("crew_engine_account_add", {
		...route(hostKey),
		engine,
		label: label.trim(),
		...(apiKey ? { api_key: apiKey.trim() } : {}),
	});
	if (!isRecord(r) || !isRecord(r.account)) throw new Error("hostd answered without an account");
	return parseAccount(r.account);
}

/** Sign an account out and forget it. */
export function removeAccount(hostKey: string, account: string): Promise<unknown> {
	return hostCall("crew_engine_account_remove", { ...route(hostKey), account });
}

/** What a row says of an account right now. */
export type AccountView = "ready" | "needs_signin" | "at_limit" | "not_installed" | "unknown";

/** The state a person reads: a hold that has not ended wins over `signed_in` (it is signed in and cannot carry work). `now` is unix seconds. */
export function viewOf(a: EngineAccount, now: number): AccountView {
	if (a.state === "not_installed") return "not_installed";
	if (a.state === "needs_signin") return "needs_signin";
	if (a.hold && a.hold.until > now) return "at_limit";
	return a.state === "signed_in" ? "ready" : "unknown";
}

/** The account's name for a person: its label, or "Default sign-in". */
export function accountName(a: Pick<EngineAccount, "label" | "default">): string {
	return a.default || a.label === "" ? m.crew_accounts_default() : a.label;
}

/** `account` of a task record (`run.account`) as a name; `undefined` for a task that names none. */
export function taskAccountName(account?: { id: string; label?: string }): string | undefined {
	if (!account) return undefined;
	return account.id === DEFAULT_ACCOUNT || !account.label ? m.crew_accounts_default() : account.label;
}

/** "At its limit until 14:00" / "At its limit, back in about 30 minutes" for a held account. */
export function holdText(h: AccountHold): string {
	const time = dateTime(h.until * 1000, { hour: "2-digit", minute: "2-digit" });
	return h.known ? m.crew_accounts_hold_until({ time }) : m.crew_accounts_hold_about({ time });
}

/** The words of an account's state. */
export function stateText(a: EngineAccount, now: number): string {
	const view = viewOf(a, now);
	if (view === "at_limit" && a.hold) return holdText(a.hold);
	if (view === "ready") return m.crew_accounts_state_ready();
	if (view === "needs_signin") return a.kind === "api_key" ? m.crew_accounts_state_key_gone() : m.crew_accounts_state_needs_signin();
	if (view === "not_installed") return m.crew_accounts_state_not_installed();
	return m.crew_accounts_state_unknown();
}

/**
 * The accounts a crewmate runs on, in the order it tries them: its own list (the ones that still exist), else every account of
 * the engine with the default first.
 */
export function poolOf(c: Pick<Crewmate, "engine">, accounts: readonly EngineAccount[]): string[] {
	const all = accounts.map((a) => a.id);
	const own = (c.engine?.accounts ?? []).filter((id) => all.includes(id));
	return own.length > 0 ? own : all;
}

/** What to send as `engine.accounts` for `ids`: an empty list (no setting) when it is every account in the server's order. */
export function listToSave(ids: readonly string[], accounts: readonly EngineAccount[]): string[] {
	const all = accounts.map((a) => a.id);
	return ids.length === all.length && ids.every((id, i) => id === all[i]) ? [] : [...ids];
}

/** `ids` with `id` moved one place `by` (-1 up, 1 down); the same list when it cannot move. */
export function moved(ids: readonly string[], id: string, by: -1 | 1): string[] {
	const i = ids.indexOf(id);
	const j = i + by;
	if (i < 0 || j < 0 || j >= ids.length) return [...ids];
	const next = [...ids];
	[next[i], next[j]] = [next[j]!, next[i]!];
	return next;
}

/** `ids` with `id` in (at the end, then the server's order is the crewmate's) or out. Never empties the list. */
export function toggled(ids: readonly string[], id: string, on: boolean, accounts: readonly EngineAccount[]): string[] {
	if (!on) return ids.length > 1 ? ids.filter((x) => x !== id) : [...ids];
	if (ids.includes(id)) return [...ids];
	const order = accounts.map((a) => a.id);
	return [...ids, id].sort((a, b) => order.indexOf(a) - order.indexOf(b));
}
