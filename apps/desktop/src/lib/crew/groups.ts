/**
 * Crew groups (#804) as the desktop reads them: a crew server hosts several groups, a crewmate is in one or in the
 * implicit default group, and the sidebar lists the crewmates of every server by group with the server shown as a
 * property of the group. Pure (no Tauri, no Svelte): the contract tests feed it the fixture hostd's own serializer
 * wrote (`testdata/crew/crew_groups.json`, `UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::groups`).
 *
 * A server that never made a group sends none and its crewmates carry no `group`: the layout is then exactly the
 * one the sidebar always had (`groupSections` of `sidebar.ts`).
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { fromWire } from "#lib/crew/permissionMode.ts";
import type { Crewmate } from "#lib/crew.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { hasOrg, parseTeams, type CrewTeam } from "#lib/crew/org.ts";
import { groupSections, type Entry, type Section } from "#lib/crew/sidebar.ts";

/** One crew group of one crew server, as `group_list` says it. */
export interface CrewGroup {
	id: string;
	name: string;
	/** Normalized repository URLs of the group's project. */
	projects: string[];
	/** Their one names, as hostd made them; absent on an older crew server. */
	projectKeys?: string[];
	/** Ids of its crewmates. */
	members: string[];
	/** `paused`: its members' tasks were cancelled and nothing of theirs starts (`group_pause`, #685). */
	status: GroupStatus;
	/** What a crewmate created in the group starts from (`group_defaults_set`, #805); empty: the crew's own rules. */
	defaults: GroupDefaults;
	/** What the group is for (#698); absent: none. */
	mission?: string;
	/** Its teams (#698), each with its members; none on a server without them. */
	teams: CrewTeam[];
}

/** What `crewmate_create` takes from a group for what the request leaves out; a missing key is no default. */
export interface GroupDefaults {
	/** As read, one of `PermissionMode`; as sent, what `toWire` gave. */
	mode?: string;
	engine?: { kind: string; model?: string };
	/** Who may fire a GitHub automation of the member that does not say (`owner`, `member`, ...). */
	authors?: string[];
}

/** The capability a crew server reports in `info.caps` when groups carry instructions, secrets and defaults (#805). */
export const GROUP_CONFIG_CAP = "group_config";

/** The defaults of a group as hostd wrote them: a key of an unexpected type is dropped, never trusted. */
export function parseDefaults(v: unknown): GroupDefaults {
	const o = (v ?? {}) as Record<string, unknown>;
	const out: GroupDefaults = {};
	const mode = fromWire(o.mode);
	if (mode) out.mode = mode;
	const e = (o.engine ?? null) as Record<string, unknown> | null;
	if (e && typeof e.kind === "string") {
		out.engine = { kind: e.kind, ...(typeof e.model === "string" ? { model: e.model } : {}) };
	}
	if (Array.isArray(o.authors)) out.authors = o.authors.filter((x): x is string => typeof x === "string");
	return out;
}

export type GroupStatus = "active" | "paused";

/** The capability a crew server reports in `info.caps` when it has `group_pause` and `group_resume`. */
export const GROUP_STATUS_CAP = "group_status";

/** The hostd command of each action on a group (`args: {id}`). */
export const GROUP_STATUS_COMMAND = { pause: "group_pause", resume: "group_resume" } as const;
export type GroupAction = keyof typeof GROUP_STATUS_COMMAND;

/** What the header of a group offers: nothing on a server without the capability. */
export const groupActions = (status: GroupStatus, supported: boolean): GroupAction[] =>
	!supported ? [] : status === "paused" ? ["resume"] : ["pause"];

/**
 * The repositories a person typed for a group (#806): URLs separated by spaces or commas; `-` alone is the empty list,
 * "any repository". hostd normalizes and refuses what is not a repository URL.
 */
export function parseProjectsInput(text: string): string[] {
	const parts = text.split(/[\s,]+/).filter(Boolean);
	return parts.length === 1 && parts[0] === "-" ? [] : parts;
}

/** The capability a crew server reports in `info.caps` when it has groups. */
export const GROUPS_CAP = "crew_groups";

/**
 * The groups of a `group_list` reply. Tolerant like every crew reader: an entry without an id or a name is skipped, a
 * key this build does not know is ignored, and anything that is not a reply is no groups at all.
 */
export function parseGroups(reply: unknown): CrewGroup[] {
	const list = (reply as { groups?: unknown } | null)?.groups;
	if (!Array.isArray(list)) return [];
	const out: CrewGroup[] = [];
	for (const g of list) {
		const o = (g ?? {}) as Record<string, unknown>;
		if (typeof o.id !== "string" || o.id === "" || typeof o.name !== "string") continue;
		const names = (v: unknown) =>
			Array.isArray(v) ? dedupeBy(v.filter((x): x is string => typeof x === "string")) : [];
		// A status this build does not know holds like a pause (a newer hostd): the safe reading.
		const status: GroupStatus = o.status === undefined || o.status === "active" ? "active" : "paused";
		out.push({
			id: o.id,
			name: o.name,
			projects: names(o.projects),
			...(o.project_keys === undefined ? {} : { projectKeys: names(o.project_keys) }),
			members: names(o.members),
			status,
			defaults: parseDefaults(o.defaults),
			...(typeof o.mission === "string" && o.mission !== "" ? { mission: o.mission } : {}),
			teams: parseTeams(o.teams),
		});
	}
	return dedupeBy(out, (g) => g.id);
}

/** Whether a crew server's `info` reply says it has groups. */
export function hasGroups(info: unknown): boolean {
	const caps = (info as { caps?: unknown } | null)?.caps;
	return Array.isArray(caps) && caps.includes(GROUPS_CAP);
}

/** Whether a crew server's `info` reply says a group carries instructions, secrets and defaults. */
export function hasGroupConfig(info: unknown): boolean {
	const caps = (info as { caps?: unknown } | null)?.caps;
	return Array.isArray(caps) && caps.includes(GROUP_CONFIG_CAP);
}

/** Whether a crew server's `info` reply says a group can be paused. */
export function hasGroupStatus(info: unknown): boolean {
	const caps = (info as { caps?: unknown } | null)?.caps;
	return Array.isArray(caps) && caps.includes(GROUP_STATUS_CAP);
}

/**
 * Reads one server's groups: whether it has them (`info.caps`) is asked again after `reset` (the server reconnected,
 * maybe upgraded), and of overlapping reads only the newest answers (a slow older reply never replaces a newer one).
 */
export class GroupsReader {
	#cap: boolean | undefined;
	#statusCap = false;
	#configCap = false;
	#orgCap = false;
	#latest = 0;

	/** Whether the server the last read answered can pause a group (`group_status`); false until one has answered. */
	get statusCap(): boolean {
		return this.#statusCap;
	}

	/** Whether the server the last read answered has group instructions, secrets and defaults (`group_config`). */
	get configCap(): boolean {
		return this.#configCap;
	}

	/** Whether the server the last read answered has teams, charters and `reports_to` (`crew_org`, #698). */
	get orgCap(): boolean {
		return this.#orgCap;
	}

	/** Forget what the server reported: the next read asks `info` again. */
	reset(): void {
		this.#cap = undefined;
		this.#statusCap = false;
		this.#configCap = false;
		this.#orgCap = false;
	}

	/** The groups, `[]` on a server without them, or `null` when a newer read started meanwhile. Throws what a call throws. */
	async read(info: () => Promise<unknown>, list: () => Promise<unknown>): Promise<CrewGroup[] | null> {
		const mine = ++this.#latest;
		let cap = this.#cap;
		let statusCap = this.#statusCap;
		let configCap = this.#configCap;
		let orgCap = this.#orgCap;
		if (cap === undefined) {
			const reply = await info();
			cap = hasGroups(reply);
			statusCap = hasGroupStatus(reply);
			configCap = hasGroupConfig(reply);
			orgCap = hasOrg(reply);
		}
		if (mine !== this.#latest) return null;
		this.#cap = cap;
		this.#statusCap = statusCap;
		this.#configCap = configCap;
		this.#orgCap = orgCap;
		const groups = cap ? parseGroups(await list()) : [];
		return mine === this.#latest ? groups : null;
	}
}

/** A group of one server with the crewmates that are in it. */
export type GroupSection = {
	hostKey: string;
	/** The server it lives on: shown next to the group's name. */
	hostName: string;
	id: string;
	name: string;
	status: GroupStatus;
	crewmates: { hostKey: string; crewmate: Crewmate }[];
};

export type Layout = {
	/** Every group of every server, server by server in the order of `servers`, each server's groups in its order. */
	groups: GroupSection[];
	/** The crewmates of no group, by server and project: where they always were. */
	sections: Section[];
};

/**
 * The sidebar's layout: the groups first, each naming its server, then the crewmates of the default group under their
 * server. A crewmate whose `group` names a group its server did not list (an older list, a group file that cannot be
 * read) stays in the default group, so it is never hidden.
 */
export function layout(
	all: Entry[],
	servers: { key: string; name: string; groups?: CrewGroup[] }[],
	hostName: (hostKey: string) => string,
): Layout {
	const known = new Map(servers.map((s) => [s.key, new Set((s.groups ?? []).map((g) => g.id))]));
	const groups: GroupSection[] = [];
	for (const s of servers) {
		for (const g of s.groups ?? []) {
			groups.push({
				hostKey: s.key,
				hostName: hostName(s.key),
				id: g.id,
				name: g.name,
				status: g.status,
				crewmates: all
					.filter((e) => e.hostKey === s.key && e.crewmate.group === g.id)
					.map(({ hostKey, crewmate }) => ({ hostKey, crewmate })),
			});
		}
	}
	return {
		groups,
		sections: groupSections(
			all.filter((e) => e.crewmate.group === undefined || !known.get(e.hostKey)?.has(e.crewmate.group)),
			servers,
		),
	};
}

/**
 * The groups as the list shows them: only the `shown` crewmates (the hero is left out). A group stays listed when it
 * has none, so an empty group can be seen; `empty` says whether it has no member at all, as opposed to only the hero.
 */
export function visibleGroups(
	groups: GroupSection[],
	shown: { hostKey: string; crewmate: { id: string } }[],
): (GroupSection & { empty: boolean })[] {
	const keys = new Set(shown.map((x) => crewmateKey(x.hostKey, x.crewmate.id)));
	return groups.map((g) => ({
		...g,
		empty: g.crewmates.length === 0,
		crewmates: g.crewmates.filter((c) => keys.has(crewmateKey(c.hostKey, c.crewmate.id))),
	}));
}
