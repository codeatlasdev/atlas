/**
 * Which engines a crew server can run right now: installed and signed in, as the onboarding's engine step asks
 * (`crew_agent_check`). The recruit conversation and the crewmate profile (changing its engine) both read it.
 */
import { invoke } from "@tauri-apps/api/core";
import { BUILTIN_AGENTS } from "#lib/agentRegistry.ts";
import { phaseFromCheck, type AgentCheck } from "#lib/crew/onboarding/engines.ts";
import { hostCall } from "#lib/host.ts";

/**
 * The engines `hostKey` has ready, in display order. A server that answered and has none ready is `[]`; one that could
 * not be asked at all (every check failed: offline, a dropped connection) REJECTS with the first reason, so "nothing is
 * set up" is never mistaken for "could not reach it".
 */
export async function readyEngines(hostKey: string): Promise<string[]> {
	// This computer is not asked over ssh: its own hostd says what is signed in.
	if (hostKey === "") {
		const r = await hostCall<{ engines: { engine: string; state: string }[] }>("crew_engine_status", {});
		const ready = new Set(r.engines.filter((e) => e.state === "signed_in").map((e) => e.engine));
		return BUILTIN_AGENTS.filter((a) => ready.has(a.id)).map((a) => a.id);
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
