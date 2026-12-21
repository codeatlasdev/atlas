/**
 * Owns: which engines take a model chosen by the person, the engine config that carries it, and the reasoning level of the
 * crewmate's engine. hostd applies `engine.model` to every turn: codex (`config.toml`), opencode (`opencode.json`), claude
 * (`--model`) and omp (`--model` and `set_model`). `engine.thinking` is applied to the session each turn runs in, a resumed one
 * too (#1064).
 */
import type { Crewmate, CrewmateEngine } from "#lib/crew.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";

export const engineKindOf = (c: Pick<Crewmate, "agent" | "engine">): string => c.engine?.kind ?? c.agent;

/** Which engines take a model is the registry's (`takes_model` in crates/atlas-core/data/agents.json). */
export const modelEditable = (c: Pick<Crewmate, "agent" | "engine">): boolean =>
	builtinAgent(engineKindOf(c))?.takes_model ?? false;

/** What hostd stores of an engine (`EngineConfig`): the rest of what `crewmate_list` says is read-only and never sent back. */
const STORED = [
	"provider",
	"base_url",
	"model",
	"thinking",
	"model_roles",
	"compaction_threshold_tokens",
	"accounts",
] as const;

/**
 * The engine config of `c` with `patch` applied (`undefined` or a blank string clears a key); what the owner set and the
 * list does not recompute (provider, base URL, thinking level, model roles, compaction threshold) stays as it is.
 * `crewmate_update` replaces the whole engine, so everything that must stay is sent.
 */
export function engineWith(
	c: Pick<Crewmate, "agent" | "engine">,
	patch: Partial<Pick<CrewmateEngine, "model" | "thinking" | "accounts">>,
): CrewmateEngine {
	const merged: Record<string, unknown> = {};
	for (const k of STORED) if (c.engine?.[k] !== undefined) merged[k] = c.engine[k];
	for (const [k, v] of Object.entries(patch)) {
		const next = typeof v === "string" ? v.trim() : v;
		if (next === undefined || next === "") delete merged[k];
		else merged[k] = next;
	}
	return { ...merged, kind: engineKindOf(c) } as CrewmateEngine;
}

/** The engine's reasoning levels (the words it takes), empty for an engine with none to set. */
export const thinkingLevels = (c: Pick<Crewmate, "engine">): string[] => c.engine?.thinking_levels ?? [];

/** The level a crewmate runs at: what is set, else what the engine reported, else nothing known. */
export const effectiveThinking = (c: Pick<Crewmate, "engine">): string | undefined =>
	c.engine?.effective?.thinking;

/** Whether the engine ran the session at another level than the one set (a model that does not take it). */
export const thinkingClamped = (c: Pick<Crewmate, "engine">): boolean =>
	c.engine?.thinking !== undefined &&
	c.engine.observed?.thinking !== undefined &&
	c.engine.observed.thinking !== c.engine.thinking &&
	c.engine.thinking !== "auto";

/** The engines whose conversation a later task can resume (`session: continue`): every built-in agent's. A terminal crewmate or a remote AG-UI agent keeps none of hostd's. */
export const continues = (c: Pick<Crewmate, "engine">): boolean => builtinAgent(c.engine?.kind) !== undefined;
