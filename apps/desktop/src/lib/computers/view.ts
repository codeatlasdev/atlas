/** What a person reads about a computer: its state in words, and when a break is worth saying. */
import { builtinAgent } from "#lib/agentRegistry.ts";
import { shortCode } from "#lib/crew/join/join.ts";
import { dateTime, list } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import type { Computer, Link, Os } from "./types.ts";

/** A break shorter than this is not said: a lid closed for a second, a Wi-Fi that changed. */
export const BLIP_MS = 5000;

/** The link as a person is told it: a break under `BLIP_MS` still reads as live. */
export function shownLink(c: Pick<Computer, "link" | "since">, now: number): Link {
	const short = c.since !== undefined && now - c.since < BLIP_MS;
	return short && (c.link === "away" || c.link === "connecting") ? "live" : c.link;
}

export type Tone = "success" | "warning" | "error" | "neutral";

/** `14:02` today, `Dec 28, 14:02` otherwise. */
export function sinceWords(since: number, now: number): string {
	const today = new Date(since).toDateString() === new Date(now).toDateString();
	return dateTime(
		since,
		today ? { timeStyle: "short" } : { month: "short", day: "numeric", hour: "numeric", minute: "2-digit" },
	);
}

export function osName(os: Os): string {
	// i18n-ignore: system names
	return { macos: "macOS", linux: "Linux", windows: "Windows" }[os];
}

export interface StateView {
	tone: Tone;
	label: string;
}

export function stateView(c: Computer, now: number): StateView {
	switch (shownLink(c, now)) {
		case "live":
			return { tone: "success", label: routeWords(c.route) };
		case "connecting":
			return { tone: "warning", label: m.computers_state_connecting() };
		case "update_needed":
			return { tone: "warning", label: m.computers_state_update_needed() };
		case "away":
			return {
				tone: "error",
				label:
					c.since === undefined
						? m.computers_state_away()
						: m.computers_state_away_since({ time: sinceWords(c.since, now) }),
			};
	}
}

function routeWords(route: Computer["route"]): string {
	switch (route) {
		case "relay":
			return m.computers_state_live_relay();
		case "ssh":
			return m.computers_state_live_ssh();
		case "direct":
			return m.computers_state_live_direct();
		default:
			return m.computers_state_live();
	}
}

/** What is wrong, and what to do about it. */
export function whyWords(code: string | undefined, name: string): string | undefined {
	switch (code) {
		case undefined:
			return undefined;
		case "computer.unreachable":
			return m.computers_why_unreachable({ name });
		case "computer.removed":
			return m.computers_why_removed({ name });
		case "computer.outdated":
			return m.computers_why_outdated({ name });
		case "computer.ssh":
			return m.computers_why_ssh({ name });
		case "computer.bad_code":
			return m.computers_why_bad_code();
		case "computer.code_unknown":
			return m.computers_why_code_unknown();
		case "computer.offline":
			return m.computers_why_offline();
		case "computer.not_confirmed":
			return m.computers_why_not_confirmed();
		case "computer.bad_link":
			return m.computers_why_bad_link();
		case "computer.needs_person":
			return m.computers_why_needs_person();
		case "computer.unknown":
		case "computer.ambiguous":
			return m.computers_why_unknown();
		default:
			return m.computers_why_other({ code });
	}
}

/** What to do about a computer in the list, in one sentence that does not say its state again. */
export function rowHint(c: Computer, now: number): string | undefined {
	const link = shownLink(c, now);
	if (link === "live") return undefined;
	if (c.why === "computer.outdated" || link === "update_needed") return m.computers_hint_outdated();
	if (c.why === "computer.unreachable") return m.computers_hint_unreachable();
	return whyWords(c.why, c.name);
}

export const engineName = (id: string): string => builtinAgent(id)?.label ?? id;

/** Whether `address` (an alias or `user@host`) is where the server of `key` is reached over SSH. */
export function isAddressOf(key: string, address: string): boolean {
	if (!key.startsWith("ssh:")) return false;
	const at = key.slice(4);
	return address === at || address === at.slice(at.indexOf("@") + 1);
}

/** Saved SSH hosts that are no computer and no server of the person: the rest are the card of that machine. */
export function otherHosts(
	saved: readonly string[],
	computers: readonly Computer[],
	servers: readonly string[],
): string[] {
	const added = new Set(computers.map((c) => c.ssh));
	return saved.filter((alias) => !added.has(alias) && !servers.some((key) => isAddressOf(key, alias)));
}

/** What `computer_add` refused with: a coded sentence of the catalog, else the message as it came. */
export function addFailure(e: unknown, target: string): string {
	const w =
		e && typeof e === "object"
			? (e as { code?: unknown; message?: unknown; args?: { why?: unknown } })
			: undefined;
	const code = typeof w?.code === "string" ? w.code : undefined;
	// The kinds of `short_code::Found` that are not a computer's: all short codes look the same.
	const other = w?.args?.why;
	if (code === "computer.bad_link" && (other === "pair" || other === "invite"))
		return m.computers_why_crew_code();
	// A code or a link is no name to call a computer by.
	const name = shortCode(target) || target.includes("://") ? m.computers_why_that_computer() : target;
	const why = code && whyWords(code, name);
	if (why) return why;
	const message = typeof e === "string" ? e : typeof w?.message === "string" ? w.message : String(e);
	return m.computers_add_failed({ why: message });
}

/** The steps of `computer_add` in order, as the events have them. */
export const ADD_STEPS = ["reach", "install", "start", "pair"] as const;

export function stepWords(step: (typeof ADD_STEPS)[number]): string {
	switch (step) {
		case "reach":
			return m.computers_step_reach();
		case "install":
			return m.computers_step_install();
		case "start":
			return m.computers_step_start();
		case "pair":
			return m.computers_step_pair();
	}
}
