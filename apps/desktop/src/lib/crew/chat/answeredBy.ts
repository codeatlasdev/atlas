import { m } from "#lib/i18n/m.ts";
import { deviceName, parseAnsweredBy, type Device } from "./authors.ts";
import type { AnsweredApproval } from "./chat.svelte.ts";

/**
 * The one line a call another person answered keeps, "Answered by Ana · 14:02 · phone · Allowed": who, when, from where (when hostd
 * says: a server from before #1316 does not) and what they decided.
 */
export function answeredLine(a: { allow: boolean; by: string; device?: Device }, time: string): string {
	const name = a.by;
	if (a.device) {
		const device = deviceName(a.device);
		return (a.allow ? m.crew_chat_people_answered_allow : m.crew_chat_people_answered_deny)({
			name,
			time,
			device,
		});
	}
	return (a.allow ? m.crew_chat_answered_by_allow : m.crew_chat_answered_by_deny)({ name, time });
}

/**
 * A call that another person answered first (`agent_approval_done` with `answered_by`, which hostd adds on a server with members):
 * the line the card keeps instead of vanishing, "Answered by Ana · 14:02 · Allowed". `null` for a call nobody named answered
 * (a timeout, a policy decision) or an event that is not one.
 */
export function answeredByOther(ev: {
	ev?: string;
	req?: string;
	decision?: string;
	answered_by?: unknown;
}): { req: string; answer: AnsweredApproval } | null {
	const by = parseAnsweredBy(ev.answered_by);
	if (ev.ev !== "agent_approval_done" || !ev.req || !by || by.at === 0) return null;
	return {
		req: ev.req,
		answer: {
			allow: ev.decision === "allow",
			scope: "once",
			at: by.at * 1000,
			by: by.name,
			...(by.device ? { device: by.device } : {}),
		},
	};
}
