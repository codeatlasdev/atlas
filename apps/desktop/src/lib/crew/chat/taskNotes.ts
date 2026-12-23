/**
 * Owns: the words under a crew task about what hostd knows beyond its reply: whether the message about it arrived
 * (`deliveries`, #1221), why it did not finish and where it stopped (`ended_because`, #1229), and what a tool that keeps
 * being refused needs (`needs`, #1233). No Svelte.
 */
import type { CrewmateTask, TaskDelivery, TaskEnded, TaskNeed } from "#lib/crew.ts";
import type { SectionId } from "#lib/crew/settings/dialogSections.ts";
import { m } from "#lib/i18n/m.ts";
import { fmtTime } from "./taskView.ts";

const WHY: Record<string, () => string> = {
	blocked: m.crew_live_why_blocked,
	rate_limited: m.crew_live_why_rate_limited,
	rejected: m.crew_live_why_rejected,
	server: m.crew_live_why_server,
	network: m.crew_live_why_network,
	no_chat: m.crew_live_why_no_chat,
	no_phone: m.crew_live_why_no_phone,
	connected: m.crew_live_why_connected,
	recent: m.crew_live_why_recent,
	off: m.crew_live_why_off,
	expired: m.crew_live_why_expired,
};

/** "Telegram: sent 09:02". A channel is a product name or the word the settings already use. */
function deliveryLine(d: TaskDelivery): string {
	const channel = d.channel === "telegram" ? "Telegram" : "Push";
	const why = (WHY[d.reason ?? ""] ?? m.crew_live_why_unknown)();
	if (d.state === "sent") return m.crew_live_delivery_sent({ channel, time: fmtTime(d.at * 1000) });
	if (d.state === "held") {
		return d.until
			? m.crew_live_delivery_held_until({ channel, time: fmtTime(d.until * 1000) })
			: m.crew_live_delivery_held({ channel });
	}
	if (d.state === "skipped") return m.crew_live_delivery_skipped({ channel, why });
	return m.crew_live_delivery_failed({ channel, why });
}

/**
 * The owner's lines of a task's deliveries (on a server with members, `me` is who reads), one string; `""` when there is
 * none. A state a newer hostd added is left out rather than guessed.
 */
export function deliveriesText(t: Pick<CrewmateTask, "deliveries">, me = "owner"): string {
	return (t.deliveries ?? [])
		.filter((d) => d.who === me && ["sent", "failed", "held", "skipped"].includes(d.state))
		.map(deliveryLine)
		.join(" · ");
}

/** The sentence of a cause; `""` for `unknown` and any class a newer hostd added: the error text says what there is. */
export function causeText(e: TaskEnded): string {
	const detail = e.detail ?? "";
	switch (e.class) {
		case "engine_limit":
			return m.crew_live_ended_engine_limit();
		case "budget":
			return m.crew_live_ended_budget();
		case "wall_time":
			return detail
				? m.crew_live_ended_wall_time_minutes({ minutes: detail })
				: m.crew_live_ended_wall_time();
		case "approval_expired":
			return m.crew_live_ended_approval_expired({ tool: detail });
		case "approval_denied":
			return m.crew_live_ended_approval_denied();
		case "policy_refused":
			return m.crew_live_ended_policy_refused({ rule: detail });
		case "oom_or_cgroup":
			return m.crew_live_ended_oom();
		case "engine_error":
			return m.crew_live_ended_engine_error();
		case "paused":
			return m.crew_live_ended_paused();
		case "server_restart":
			return m.crew_live_ended_server_restart();
		default:
			return "";
	}
}

export function stoppedText(e: TaskEnded): string {
	if (!e.stopped_at) return "";
	return e.item && e.of
		? m.crew_live_stopped_at_item({ step: e.stopped_at, item: e.item, of: e.of })
		: m.crew_live_stopped_at({ step: e.stopped_at });
}

export function needText(n: TaskNeed, name: string): string {
	const args = { name, what: n.label ?? n.what, tool: n.tool };
	if (n.kind === "grant") return m.crew_live_need_grant(args);
	if (n.kind === "sign_in") return m.crew_live_need_sign_in(args);
	if (n.kind === "secret") return m.crew_live_need_secret(args);
	return m.crew_live_need_rule(args);
}

/**
 * The profile section where a need other than a rule is fixed: an external server's sign-in is a secret its definition
 * names, so it is replaced there; a grant is given under the tools.
 */
export function needSection(n: TaskNeed): SectionId {
	return n.kind === "grant" ? "tools" : "secrets";
}
