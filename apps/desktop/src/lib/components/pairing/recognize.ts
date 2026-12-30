/**
 * What a "code or link" field says it was given, before anything is pressed, and whether a paste of it is complete
 * enough to go on by itself. Words and rules only; the kinds are `inputKind`'s (`crew/join/join.ts`).
 */
import { inputKind, shortCode } from "#lib/crew/join/join.ts";
import { isInviteInput } from "#lib/crew/invite/invite.ts";
import { m } from "#lib/i18n/m.ts";

/** `join`: Add a crew server. `computers`: Computers and servers, Add, which also takes `user@host`. */
export type Where = "join" | "computers";

export interface Seen {
	text: string;
	/** It will not work here, or not without something more. */
	warn?: boolean;
	/** A whole code or link for this place: a paste of it goes on by itself. */
	complete?: boolean;
}

const COMPUTER_LINK = /^atlas-computer:\/\//i;

export function recognize(text: string, where: Where): Seen | null {
	const t = text.trim();
	switch (inputKind(t)) {
		case "empty":
			return null;
		case "short": {
			const code = shortCode(t)!;
			// Lower case letters may also name an SSH host: the computer tries the code first.
			if (where === "computers" && !/[-A-Z]/.test(t)) return { text: m.pairing_seen_maybe_ssh({ code }) };
			return { text: m.pairing_seen_code({ code }), complete: true };
		}
		case "code":
			return where === "join"
				? { text: m.pairing_seen_digits() }
				: { text: m.pairing_seen_wrong_digits(), warn: true };
		case "invite_code":
			return where === "join"
				? { text: m.pairing_seen_invite_code() }
				: { text: m.pairing_seen_wrong_invite(), warn: true };
		case "link": {
			if (isInviteInput(t))
				return where === "join"
					? { text: m.pairing_seen_invite(), complete: true }
					: { text: m.pairing_seen_wrong_invite(), warn: true };
			if (COMPUTER_LINK.test(t) && where === "join")
				return { text: m.pairing_seen_wrong_computer(), warn: true };
			if (!COMPUTER_LINK.test(t) && !/^atlas-mobile:\/\//i.test(t))
				return { text: m.pairing_seen_other_link(), warn: true };
			const name = /[?&]name=([^&#]*)/.exec(t)?.[1];
			const said = name ? decodeURIComponent(name.replace(/\+/g, " ")) : "";
			return {
				text: said ? m.pairing_seen_link({ name: said }) : m.pairing_seen_link_plain(),
				complete: true,
			};
		}
		case "mistyped":
			// With a dash it was meant as a code; a bare word of that length may be a host.
			if (where === "join" || t.includes("-")) return { text: m.pairing_seen_mistyped(), warn: true };
			return { text: m.pairing_seen_ssh({ target: t }) };
		default:
			return where === "computers" && !/\s/.test(t) ? { text: m.pairing_seen_ssh({ target: t }) } : null;
	}
}
