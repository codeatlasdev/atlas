/**
 * Invites to a crew server (#1313): what the owner makes (`invite_create`), what the person who opens the link sees
 * before joining (`invite_preview`) and the words of both. Pure: no Svelte, no Tauri, bun-testable. The role table
 * (`can`, `cannot`) comes from hostd with every reply, so the sentences here are written from the one table hostd
 * enforces; this module never lists what a role may do.
 */
import {
	cannotSentence as roleCannot,
	canSentence as roleCan,
	memberRole,
} from "#lib/crew/people/roleText.ts";
import { type PersonProject, projectLabel } from "#lib/crew/people/people.ts";
import { dateTime, list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

/** Who can be invited: a crew has one owner. */
export type InviteRole = "operator" | "viewer";

export const ROLES: InviteRole[] = ["operator", "viewer"];

/** The default is a day; hostd refuses past 7 days. */
export const EXPIRY_SECONDS = [3600, 24 * 3600, 3 * 24 * 3600, 7 * 24 * 3600] as const;
export const DEFAULT_EXPIRY = 24 * 3600;

/** The words of an expiry choice. */
export function expiryLabel(seconds: number): string {
	switch (seconds) {
		case 3600:
			return m.crew_invite_expiry_1h();
		case 24 * 3600:
			return m.crew_invite_expiry_24h();
		case 3 * 24 * 3600:
			return m.crew_invite_expiry_3d();
		default:
			return m.crew_invite_expiry_7d();
	}
}

/** Where someone with no Atlas yet downloads it. */
export const INSTALL_URL = "https://atlas.codeatlas.com.br/download/";

/** An invite as hostd lists it (`invite_list`): never a token or a link. */
export interface InviteRecord {
	id: string;
	role: InviteRole;
	/** The projects it is for; absent: the whole server. */
	projects?: PersonProject[];
	name?: string;
	note?: string;
	created_at: number;
	expires_at: number;
	/** The member who made it (`owner`). */
	created_by: string;
	state: "pending" | "locked" | "expired" | "redeemed" | "revoked";
}

/** The reply of `invite_create` and `invite_renew`: the only moment the token exists outside the invitee's copy. */
export interface Created {
	invite: InviteRecord;
	token: string;
	/** `K7QF2-M9XTP`: finds the server by itself, for ten minutes. Absent from an older server. */
	short_code?: string;
	short_expires_in_s?: number;
	/** The token grouped for reading aloud: `ABCD-EFGH-JKMN-PQRS`. */
	code: string;
	/** The join page, with the invite in its `#` fragment: what is shared and what the QR code holds. */
	link: string;
	/** `atlas://crew/join?...`: opens Atlas directly. */
	app_link: string;
	/** The server's id: with the `code`, all that joining without the link takes. */
	node: string;
	/** Ability ids of the role (`member_list.roles`). */
	can: string[];
	cannot: string[];
	/** `named: false`: the owner never gave a name, so "Owner" is not one. */
	owner: { name: string | null; named: boolean };
}

/** One crewmate of the preview: the face and a line of what it does. */
export interface PreviewCrewmate {
	id: string;
	name: string;
	role: string;
	look?: unknown;
}

/** `invite_preview` as the join sheet reads it. */
export interface Preview {
	id: string;
	role: InviteRole;
	projects?: PersonProject[];
	name?: string | null;
	note?: string | null;
	expires_at: number;
	server: { name: string; node_id: string };
	/** `named: false`: the owner never gave a name, so "Owner" is not one. */
	owner: { name: string | null; named: boolean };
	invited_by: { id: string; name: string } | null;
	can: string[];
	cannot: string[];
	crewmates: PreviewCrewmate[];
}

/** `{already}`: this computer is on that server, so nothing is asked of the invite. */
export interface AlreadyHere {
	already: { key: string; name: string };
}

export function isAlready(p: Preview | AlreadyHere): p is AlreadyHere {
	return "already" in p;
}

/** What joining answers (`crew_invite_join`): the entry, and the server's welcome (`null` when it was already here). */
export interface Joined {
	key: string;
	name: string;
	already: boolean;
	welcome: {
		member: { id: string; name: string; role: InviteRole };
		note: string | null;
		owner: { name: string | null; named: boolean };
		can: string[];
		cannot: string[];
		hostname: string;
	} | null;
}

/** A role's name in the app's language (`operator`: "operator"). */
export function roleWord(role: string): string {
	return memberRole(role) ?? role;
}

/** The projects as one text: "AC", "AC and Site". */
export const projectNames = (projects: readonly PersonProject[]): string =>
	list(projects.map(projectLabel), "conjunction");

/** Where an invite leads: the server, or "AC on north". */
export const inviteTo = (server: string, projects: readonly PersonProject[] | undefined): string =>
	projects?.length ? m.crew_invite_project_on({ projects: projectNames(projects), server }) : server;

/**
 * "You can see crewmates, tasks and the audit, start and cancel tasks." and "You cannot …": what a role can and cannot do
 * as the People screen words it (`people/roleText.ts`, the one source), from the role table hostd sends with every reply
 * (`can`, `cannot`). `""` when the role has none of one kind. With `projects`, what they see is those and nothing else,
 * whatever "see" means on the whole server.
 */
export function roleSentences(
	role: string,
	can: readonly string[],
	cannot: readonly string[],
	projects?: readonly PersonProject[],
) {
	const only = projects?.length ? m.crew_invite_sees_only({ projects: projectNames(projects) }) : "";
	const row = { can: can.filter((a) => !only || a !== "see"), cannot: [...cannot] };
	const c = roleCan(row);
	const n = roleCannot(row);
	return {
		can: [only, c ? m.crew_invite_can_sentence({ list: c }) : ""].filter(Boolean).join(" "),
		cannot: n ? m.crew_invite_cannot_sentence({ list: n }) : "",
	};
}

/** What the owner sends along with the link: who invites, to which server, what the role allows, the link, where to get Atlas. */
export function inviteMessage(c: Created, server: string): string {
	const owner = c.owner.named ? c.owner.name : null;
	const said = roleSentences(c.invite.role, c.can, c.cannot, c.invite.projects);
	const args = {
		owner: owner ?? "",
		server: inviteTo(server, c.invite.projects),
		role: roleWord(c.invite.role),
		can: said.can,
		cannot: said.cannot,
		link: c.link,
		install: INSTALL_URL,
		expires: dateTime(c.invite.expires_at * 1000),
	};
	return owner ? m.crew_invite_message_named(args) : m.crew_invite_message_unnamed(args);
}

/** What a join link looks like when pasted anywhere: the app's scheme, or the join page with the invite in its fragment. */
export function isInviteInput(text: string): boolean {
	const t = text.trim();
	return /^atlas:\/\/crew\/join(?:[?/#]|$)/i.test(t) || (/\/join#/.test(t) && /invite=/.test(t));
}

/** The reasons a join is refused for good: the sheet says which and who to ask. */
export type Ended = "expired" | "used" | "revoked" | "locked";

export function endedOf(kind: string): Ended | null {
	switch (kind) {
		case "invite_expired":
			return "expired";
		case "invite_used":
			return "used";
		case "invite_revoked":
			return "revoked";
		case "invite_locked":
			return "locked";
		default:
			return null;
	}
}

/** The first sentence of what a crewmate does, for its hello: up to its first full stop or line, cut at 120 characters. */
export function firstSentence(text: string, max = 120): string {
	const t = text.trim().replace(/\s+/g, " ");
	const stop = t.search(/[.!?](\s|$)/);
	const s = stop >= 0 ? t.slice(0, stop + 1) : t;
	return s.length > max ? `${s.slice(0, max - 1).trimEnd()}…` : s;
}
