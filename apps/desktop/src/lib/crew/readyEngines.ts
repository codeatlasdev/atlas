/**
 * Which engines a crew server can run right now: installed and signed in, as the onboarding's engine step asks
 * (`crew_agent_check`). The recruit conversation and the crewmate profile (changing its engine) both read it.
 */
import { invoke } from "@tauri-apps/api/core";
import { BUILTIN_AGENTS } from "#lib/agentRegistry.ts";
import { phaseFromCheck, type AgentCheck } from "#lib/crew/onboarding/engines.ts";
import { hostCall } from "#lib/host.ts";

/**
 * How long an engine of this computer may take to say it is signed in before the list goes on without it. A first
 * `opencode auth list` takes over 20 s; hostd keeps its answer for the next time.
 */
export const engineLimit = { ms: 3000 };

/**
 * What this computer's own hostd says of `engine`: `signed_in`, `needs_signin`, `not_installed`, or `unknown` when it did
 * not answer in 20 s. One is asked at a time, a slow one holds no other. hostd answers from what it kept of the last
 * time; `refresh` asks the engine again.
 */
export async function stateHere(engine: string, refresh = false): Promise<string> {
	const r = await hostCall<{ engines: { engine: string; state: string }[] }>("crew_engine_status", {
		engine,
		refresh,
	});
	return r.engines.find((e) => e.engine === engine)?.state ?? "unknown";
}

const readyHere = async (engine: string) => (await stateHere(engine)) === "signed_in";

/**
 * The engines `hostKey` has ready, in display order. A server that answered and has none ready is `[]`; one that could
 * not be asked at all (every check failed: offline, a dropped connection) REJECTS with the first reason, so "nothing is
 * set up" is never mistaken for "could not reach it".
 */
export async function readyEngines(hostKey: string): Promise<string[]> {
	// This computer is not asked over ssh: its own hostd says what is signed in.
	if (hostKey === "") {
		const late = Promise.withResolvers<false>();
		const timer = setTimeout(() => late.resolve(false), engineLimit.ms);
		const here = await Promise.allSettled(
			BUILTIN_AGENTS.map((a) => Promise.race([readyHere(a.id), late.promise])),
		);
		clearTimeout(timer);
		const refused = here.filter((c): c is PromiseRejectedResult => c.status === "rejected");
		if (refused.length === here.length) throw refused[0].reason;
		return BUILTIN_AGENTS.filter((_, i) => {
			const c = here[i];
			return c.status === "fulfilled" && c.value;
		}).map((a) => a.id);
	}
	const checks = await Promise.allSettled(
		BUILTIN_AGENTS.map((a) => invoke<AgentCheck>("crew_agent_check", { hostKey, agentId: a.id })),
	);
	const failed = checks.filter((c): c is PromiseRejectedResult => c.status === "rejected");
	if (failed.length === checks.length) throw failed[0].reason;
	return BUILTIN_AGENTS.filter((_, i) => {
		const c = checks[i];
		return c.status === "fulfilled" && phaseFromCheck(c.value) === "ready";
	}).map((a) => a.id);
}
