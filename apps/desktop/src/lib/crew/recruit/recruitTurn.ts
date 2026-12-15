/**
 * Owns: the crewmate's own words while it is recruited (`crew_recruit_turn`): which servers and engines can speak, and
 * what is taken from a reply. Pure. The reply comes from a model, so every field is untrusted: the flow validates a name
 * and a job the way it validates typed ones, and a reply with nothing to say is no reply.
 */

/** The capability a crew server reports in `info.caps` when it answers `crew_recruit_turn`. */
export const RECRUIT_TURN_CAP = "crew_recruit_turn";

export function hasRecruitTurn(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(RECRUIT_TURN_CAP);
}

/** The engines the server can run a recruit turn on (anything else is refused with `crew.recruit.unsupported_engine`). */
const SPEAKERS = new Set(["claude", "omp"]);

export const canSpeak = (agent: string): boolean => SPEAKERS.has(agent);

/** How long the person waits for the crewmate's own words before the canned ones are used. */
export const TURN_WAIT_MS = 20_000;

export interface TurnReply {
	say: string;
	name?: string;
	role?: string;
}

const text = (v: unknown): string | undefined => (typeof v === "string" && v.trim() ? v.trim() : undefined);

/** The usable part of a `crew_recruit_turn` reply; null when it has no `say`. */
export function parseTurnReply(raw: unknown): TurnReply | null {
	if (!raw || typeof raw !== "object") return null;
	const r = raw as Record<string, unknown>;
	const say = text(r.say);
	return say ? { say, name: text(r.name), role: text(r.role) } : null;
}
