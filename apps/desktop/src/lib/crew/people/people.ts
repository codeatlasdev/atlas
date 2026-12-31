/**
 * The people of a crew server (`member_list`, #1254 and #1314): the reply as hostd writes it, parsed once, and the
 * small rules a screen needs on top of it (who comes first, what a past record names, what a role cannot do here).
 * Pure: no Svelte, no IPC, bun-testable. The words of "can" and "cannot" are `roleText.ts`.
 */

import { dedupeBy } from "#lib/dedupe.ts";
import { m } from "#lib/i18n/m.ts";

export type RoleId = "owner" | "operator" | "viewer";

/** A device that is a person's (a phone, or a desktop paired over iroh), as `member_list` lists it. */
export interface PersonDevice {
	node_id: string;
	name: string;
	/** Unix seconds. */
	paired_at?: number;
	/** A stream from the device is open now. */
	connected: boolean;
	/** `desktop` for an Atlas Desktop paired over iroh; absent for a phone. */
	kind?: string;
	/** Unix seconds: when the device last connected, disconnected or acted. Absent until it first connects. */
	last_seen?: number;
}

/** One project (crew group) somebody is on the server for, with their role in it. */
export interface PersonProject {
	/** The group's id. */
	group: string;
	/** Absent when the server cannot read the group any more. */
	name?: string;
	role: RoleId;
}

export interface Person {
	/** `owner`, or `m-` and eight hex digits. */
	id: string;
	name: string;
	/** Of the whole server; for somebody with `projects`, the highest of them. */
	role: RoleId;
	/** They see these projects and nothing else of the server. Absent: the whole server. */
	projects?: PersonProject[];
	github?: { login: string; id: number };
	/** Unix seconds; 0 for the owner. */
	created_at: number;
	/** The owner's entry only: they gave a name. `false`: "Owner" is hostd's placeholder, not a name. */
	named?: boolean;
	/** The id of whoever added them. */
	invited_by?: string;
	/** Unix seconds: the latest of their devices' `last_seen`. Absent when none was ever seen. */
	last_active?: number;
	/** How many Telegram chats and push tokens reach them (`channels`); absent on a server that does not say. */
	channels?: { telegram: number; push: number };
	/**
	 * Their devices still paired. ABSENT when the asker may not see them (a member sees only their own): "not shown",
	 * which is not the same as "none".
	 */
	devices?: PersonDevice[];
}

/** Someone who was removed or left: what a past task or audit line that still carries their id names them by. */
export interface Former {
	id: string;
	name: string;
	role: RoleId;
	removed_at: number;
}

/** One role of `member_list.roles`: the abilities it has and the ones it lacks, in hostd's order. */
export interface RoleRow {
	role: RoleId;
	can: string[];
	cannot: string[];
}

export interface People {
	/** Whether any member besides the owner is on record. */
	active: boolean;
	/** The id of whoever asked. */
	me: string;
	members: Person[];
	former: Former[];
	roles: RoleRow[];
}

const ROLES: readonly string[] = ["owner", "operator", "viewer"];
const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const isRole = (v: unknown): v is RoleId => typeof v === "string" && ROLES.includes(v);
const strs = (v: unknown): string[] =>
	Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
const num = (v: unknown): number | undefined => (typeof v === "number" && Number.isFinite(v) ? v : undefined);

function device(raw: unknown): PersonDevice | null {
	if (!isObj(raw) || typeof raw.node_id !== "string") return null;
	return {
		node_id: raw.node_id,
		name: typeof raw.name === "string" ? raw.name : "",
		paired_at: num(raw.paired_at),
		connected: raw.connected === true,
		kind: typeof raw.kind === "string" ? raw.kind : undefined,
		last_seen: num(raw.last_seen),
	};
}

/** `projects` of a person or an invite; `undefined` for somebody of the whole server. */
export function parseProjects(raw: unknown): PersonProject[] | undefined {
	if (!Array.isArray(raw)) return undefined;
	const all = raw.flatMap((p): PersonProject[] =>
		isObj(p) && typeof p.group === "string" && isRole(p.role)
			? [{ group: p.group, role: p.role, ...(typeof p.name === "string" ? { name: p.name } : {}) }]
			: [],
	);
	return dedupeBy(all, (p) => p.group);
}

/** What a project of a person is called: its name, else the id the server still holds. */
export const projectLabel = (p: PersonProject): string => p.name ?? p.group.slice(0, 8);

function person(raw: unknown): Person | null {
	if (!isObj(raw) || typeof raw.id !== "string" || typeof raw.name !== "string" || !isRole(raw.role))
		return null;
	const gh = raw.github;
	return {
		id: raw.id,
		name: raw.name,
		role: raw.role,
		projects: parseProjects(raw.projects),
		github:
			isObj(gh) && typeof gh.login === "string" && typeof gh.id === "number"
				? { login: gh.login, id: gh.id }
				: undefined,
		created_at: num(raw.created_at) ?? 0,
		named: typeof raw.named === "boolean" ? raw.named : undefined,
		invited_by: typeof raw.invited_by === "string" ? raw.invited_by : undefined,
		last_active: num(raw.last_active),
		channels:
			isObj(raw.channels) && num(raw.channels.telegram) !== undefined && num(raw.channels.push) !== undefined
				? { telegram: num(raw.channels.telegram)!, push: num(raw.channels.push)! }
				: undefined,
		devices: Array.isArray(raw.devices)
			? dedupeBy(
					raw.devices.map(device).filter((d): d is PersonDevice => d !== null),
					(d) => d.node_id,
				)
			: undefined,
	};
}

/**
 * `member_list`'s reply, or `null` when it is not one: a server that answered something else is a failed read, never
 * "nobody here". A member this build cannot read (a role it does not know) is skipped, not guessed at.
 */
export function parsePeople(raw: unknown): People | null {
	if (!isObj(raw) || !Array.isArray(raw.members) || typeof raw.me !== "string") return null;
	const members = dedupeBy(
		raw.members.map(person).filter((p): p is Person => p !== null),
		(p) => p.id,
	);
	if (!members.some((p) => p.id === "owner")) return null;
	const former = Array.isArray(raw.former)
		? raw.former.flatMap((f): Former[] =>
				isObj(f) && typeof f.id === "string" && typeof f.name === "string" && isRole(f.role)
					? [{ id: f.id, name: f.name, role: f.role, removed_at: num(f.removed_at) ?? 0 }]
					: [],
			)
		: [];
	const roles = Array.isArray(raw.roles)
		? raw.roles.flatMap((r): RoleRow[] =>
				isObj(r) && isRole(r.role)
					? [{ role: r.role, can: dedupeBy(strs(r.can)), cannot: dedupeBy(strs(r.cannot)) }]
					: [],
			)
		: [];
	return {
		active: raw.active === true,
		me: raw.me,
		members,
		former: dedupeBy(former, (f) => f.id),
		roles: dedupeBy(roles, (r) => r.role),
	};
}

/** The role of the person who asked: `owner` when the list does not say (hostd enforces whatever this guesses). */
export function myRole(p: People): RoleId {
	return p.members.find((x) => x.id === p.me)?.role ?? "owner";
}

/** Whether the asker is the owner of the server. */
export const isOwner = (p: People): boolean => p.me === "owner";

/**
 * The order of the list: the owner first, then everyone as hostd listed them. For a member who is not the owner their
 * own entry comes first, so the thing they can act on is the first thing they see.
 */
export function ordered(p: People): Person[] {
	if (isOwner(p)) return p.members;
	const me = p.members.find((x) => x.id === p.me);
	return me ? [me, ...p.members.filter((x) => x.id !== p.me)] : p.members;
}

/** The name to show: an owner nobody named has hostd's English placeholder, which is not shown in another language. */
export function displayName(p: Pick<Person, "id" | "name" | "named">): string {
	return p.id === "owner" && p.named === false ? m.crew_people_owner_name() : p.name;
}

/**
 * Who `id` is, for a record that carries only the id (a task's creator, an audit line): the member's name, the name of
 * someone who left, or `null` when nothing is known.
 */
export function nameOf(p: People, id: string): string | null {
	const member = p.members.find((x) => x.id === id);
	return member ? displayName(member) : (p.former.find((f) => f.id === id)?.name ?? null);
}

/** The devices of `person` that can be given back: all of them when the asker is the owner, else only the asker's own. */
export const canRevoke = (p: People, who: Person): boolean => isOwner(p) || who.id === p.me;

/** Whether a role can be changed to the other operator/viewer one: any member but the owner, by the owner. */
export const canChangeRole = (p: People, who: Person): boolean => isOwner(p) && who.id !== "owner";

/** Whether `who` can be removed from the server by the asker: the owner removes anyone but themselves. */
export const canRemove = (p: People, who: Person): boolean => isOwner(p) && who.id !== "owner";

/** A role the owner may give: the owner is not invitable and not assignable. */
export const GIVABLE: readonly RoleId[] = ["operator", "viewer"];

/**
 * Lowering a role takes the cards that role could answer off the person's screen (#1254 states): what the confirmation
 * names. `true` when the move is from a role that may answer to one that may not.
 */
export const losesAnswering = (from: RoleId, to: RoleId): boolean => from === "operator" && to === "viewer";
