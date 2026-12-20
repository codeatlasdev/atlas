/**
 * Owns: who has a crewmate's chat open and who is typing in it (`crew_presence` of hostd, #1316), as the desktop reads it. Pure.
 * hostd pushes `{ev: "crew_presence", crewmate_id, people: [{id, name, device, typing}]}` whenever the people of a chat change
 * and replies the same list to `crew_presence_set`.
 */
import { type Device } from "#lib/crew/chat/authors.ts";
import { m } from "#lib/i18n/m.ts";

export interface Here {
	id: string;
	name: string;
	/** Where they are on: `desktop` or `phone`. */
	device: Device;
	typing: boolean;
}

/** How often a chat that is open says so when hostd gave no time of its own (`crew::presence::HEARTBEAT_S`). */
export const HEARTBEAT_MS = 8_000;

/** How long after the last keystroke the person still counts as typing. */
export const TYPING_HOLD_MS = 4_000;

/** The least time between two "typing" messages for one stretch of typing. */
export const TYPING_EVERY_MS = 1_000;

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** The people of a presence list (a push's or a reply's `people`); a malformed one is read as nobody. */
export function parseHere(raw: unknown): Here[] {
	if (!Array.isArray(raw)) return [];
	return raw.flatMap((p): Here[] =>
		isObj(p) && typeof p.id === "string" && typeof p.name === "string"
			? [
					{
						id: p.id,
						name: p.name,
						device: p.device === "phone" ? "phone" : "desktop",
						typing: p.typing === true,
					},
				]
			: [],
	);
}

/** A `crew_presence` push: whose chat and who is in it; `null` for any other event. */
export function parsePresencePush(ev: unknown): { crewmateId: string; people: Here[] } | null {
	if (!isObj(ev) || ev.ev !== "crew_presence" || typeof ev.crewmate_id !== "string") return null;
	return { crewmateId: ev.crewmate_id, people: parseHere(ev.people) };
}

/** The people besides the asker. */
export const others = (people: Here[], me: string): Here[] => people.filter((p) => p.id !== me);

/** "Luan is typing…", "Luan and Ana are typing…" (the people typing, never the asker); empty when nobody is. */
export function typingLine(people: Here[], me: string, nameOf: (h: Here) => string): string {
	const names = others(people, me)
		.filter((p) => p.typing)
		.map(nameOf);
	if (names.length === 0) return "";
	if (names.length === 1) return m.crew_chat_people_typing_one({ name: names[0]! });
	if (names.length === 2) return m.crew_chat_people_typing_two({ first: names[0]!, second: names[1]! });
	return m.crew_chat_people_typing_many({ first: names[0]!, count: names.length - 1 });
}

/** The label of the faces in a header: "Luan is here", "Luan and Ana are here"; a screen reader reads it. */
export function hereLine(people: Here[], me: string, nameOf: (h: Here) => string): string {
	const names = others(people, me).map(nameOf);
	if (names.length === 0) return "";
	if (names.length === 1) return m.crew_chat_people_here_one({ name: names[0]! });
	if (names.length === 2) return m.crew_chat_people_here_two({ first: names[0]!, second: names[1]! });
	return m.crew_chat_people_here_many({ first: names[0]!, count: names.length - 1 });
}
