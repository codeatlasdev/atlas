/**
 * Owns: who wrote a message and who answered a card on a crew shared by several people (#1316): the records hostd keeps
 * (`crew::author`) read once, the words that name them ("Luan", "Eduardo (via Koatla)", "You") and the one question that
 * turns all of it on: is this chat shared? Pure: no Svelte, no IPC.
 *
 * The contract with #1317 (people outside the crew through an app): a user message and a task carry
 * `author: {kind: "member" | "end_user", id, name, via?}`. A member's `id` is the member's id (`owner` for the owner); an
 * end user's is the id the app gave them, `name` how the app names them, `via` the app. hostd fills `member` today; the
 * thread already draws an `end_user` as "Eduardo (via Koatla)".
 */
import type { People } from "#lib/crew/people/people.ts";
import { displayName } from "#lib/crew/people/people.ts";
import { m } from "#lib/i18n/m.ts";

export type AuthorKind = "member" | "end_user";

/** The person behind a message. */
export interface Author {
	kind: AuthorKind;
	id: string;
	name: string;
	/** The app an `end_user` came through (`Koatla`). Never set for a member. */
	via?: string;
}

/** Where a person answered from. */
export type Device = "desktop" | "phone" | "telegram";

/** Who answered a card, a question or a held call, and when (unix seconds) and from where. */
export interface AnsweredBy {
	/** The member's id (an end user's own id when `kind` says so). */
	member: string;
	name: string;
	/** Unix seconds. */
	at: number;
	device?: Device;
	kind?: AuthorKind;
	via?: string;
}

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);
const kindOf = (v: unknown): AuthorKind => (v === "end_user" ? "end_user" : "member");
const deviceOf = (v: unknown): Device | undefined =>
	v === "desktop" || v === "phone" || v === "telegram" ? v : undefined;

/** An `author` as hostd writes it; `null` for anything that is not one (a name is required, the rest is not guessed). */
export function parseAuthor(raw: unknown): Author | null {
	if (!isObj(raw) || typeof raw.id !== "string" || typeof raw.name !== "string" || raw.name === "")
		return null;
	return {
		kind: kindOf(raw.kind),
		id: raw.id,
		name: raw.name,
		...(typeof raw.via === "string" && raw.via !== "" ? { via: raw.via } : {}),
	};
}

/** An `answered_by` (or `answer_by`) as hostd writes it; `null` when nobody is named. */
export function parseAnsweredBy(raw: unknown): AnsweredBy | null {
	if (!isObj(raw) || typeof raw.member !== "string" || typeof raw.name !== "string" || raw.name === "")
		return null;
	return {
		member: raw.member,
		name: raw.name,
		at: typeof raw.at === "number" ? raw.at : 0,
		...(deviceOf(raw.device) ? { device: deviceOf(raw.device) } : {}),
		...(raw.kind === "end_user" ? { kind: "end_user" as const } : {}),
		...(typeof raw.via === "string" && raw.via !== "" ? { via: raw.via } : {}),
	};
}

/** `answered_by` as the person it names, so one function words both. */
export const answererAsAuthor = (a: AnsweredBy): Author => ({
	kind: a.kind ?? "member",
	id: a.member,
	name: a.name,
	...(a.via ? { via: a.via } : {}),
});

/**
 * More than one person on the server: the chat names its authors. A server with one person (nobody added) reads exactly as it
 * did, and so does one whose only member is the owner.
 */
export const isShared = (p: People | null | undefined): boolean => !!p && p.active && p.members.length > 1;

/** Whether `a` is the person who asks (`member_list.me`): only a member can be. */
export const isMe = (a: Author, p: People | null | undefined): boolean =>
	!!p && a.kind === "member" && a.id === p.me;

/**
 * How `a` is named in the chat: the member's name as the People list has it now (a renamed member reads by their new name, one
 * who left by the name they had), "You" for the asker, and "Eduardo (via Koatla)" for a person outside the crew.
 */
export function authorName(a: Author, p?: People | null): string {
	if (a.kind === "end_user")
		return a.via ? m.crew_chat_people_author_via({ name: a.name, via: a.via }) : a.name;
	if (isMe(a, p)) return m.crew_chat_people_author_you();
	const member = p?.members.find((x) => x.id === a.id);
	return member ? displayName(member) : a.name;
}

/** The name without "You": a line that says who acted ("Asked by Luan", "Allowed by Matheus"). */
export function authorNamed(a: Author, p?: People | null): string {
	if (a.kind === "end_user") return authorName(a, p);
	const member = p?.members.find((x) => x.id === a.id);
	return member ? displayName(member) : a.name;
}

/** The word for where a person answered from. */
export function deviceName(d: Device): string {
	switch (d) {
		case "desktop":
			return m.crew_chat_people_device_desktop();
		case "phone":
			return m.crew_chat_people_device_phone();
		case "telegram":
			return m.crew_chat_people_device_telegram();
	}
}
