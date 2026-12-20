import type { AnsweredApproval } from "./chat.svelte.ts";

/**
 * A call that another person answered first (`agent_approval_done` with `answered_by`, which hostd adds on a server with members):
 * the line the card keeps instead of vanishing, "Answered by Ana · 14:02 · Allowed". `null` for a call nobody named answered
 * (a timeout, a policy decision) or an event that is not one.
 */
export function answeredByOther(ev: {
	ev?: string;
	req?: string;
	decision?: string;
	answered_by?: { name?: string; at?: number };
}): { req: string; answer: AnsweredApproval } | null {
	const by = ev.answered_by;
	if (ev.ev !== "agent_approval_done" || !ev.req || !by?.name || typeof by.at !== "number") return null;
	return {
		req: ev.req,
		answer: { allow: ev.decision === "allow", scope: "once", at: by.at * 1000, by: by.name },
	};
}
