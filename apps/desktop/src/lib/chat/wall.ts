/**
 * Owns: what stopped a turn, read from the engine's own words, and what to call it. Only the walls with a way out of
 * their own are told apart; anything else stays a plain failure.
 */
import { m } from "#lib/i18n/m.ts";

type Wall = "limit" | "signed_out" | "network" | "gone";

const WALLS: [Wall, RegExp][] = [
	["limit", /usage limit|rate[ _-]?limit|limit (was )?reached|\b429\b|\bquota\b|credit balance/i],
	["signed_out", /\b401\b|not (signed|logged) in|signed[ _]out|unauthori[sz]ed|invalid api key|\/login\b/i],
	[
		"network",
		/ENOTFOUND|ECONNREFUSED|ECONNRESET|ETIMEDOUT|EAI_AGAIN|fetch failed|network error|connection (error|refused|reset)/i,
	],
	["gone", /\bexited\b|\bengine (is gone|died)\b|broken pipe|not installed/i],
];

export const wallOf = (why: string | undefined): Wall | undefined =>
	WALLS.find(([, r]) => r.test(why ?? ""))?.[0];

export function wallTitle(why: string | undefined, engine: string): string {
	const wall = wallOf(why);
	if (wall === "limit") return m.chat_finish_limit({ engine });
	if (wall === "signed_out") return m.chat_signed_out({ engine });
	if (wall === "network") return m.chat_finish_network({ engine });
	if (wall === "gone") return m.chat_finish_engine_gone({ engine });
	return m.chat_failed();
}
