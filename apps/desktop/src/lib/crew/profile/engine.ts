/**
 * Owns: which engines take a model chosen by the person, and the engine config that carries it. hostd writes the
 * crewmate's `engine.model` into the engine's own config before every turn for codex (`config.toml`) and opencode
 * (`opencode.json`); claude and omp choose their model themselves, so there is nothing to set for them.
 */
import type { Crewmate, CrewmateEngine } from "#lib/crew.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";

export const engineKindOf = (c: Pick<Crewmate, "agent" | "engine">): string => c.engine?.kind ?? c.agent;

/** Which engines take a model is the registry's (`takes_model` in crates/atlas-core/data/agents.json). */
export const modelEditable = (c: Pick<Crewmate, "agent" | "engine">): boolean =>
	builtinAgent(engineKindOf(c))?.takes_model ?? false;

/** The engine config of `c` with `model` (blank clears it); the provider and base URL stay as they are. */
export function engineWithModel(c: Pick<Crewmate, "agent" | "engine">, model: string): CrewmateEngine {
	const { model: _old, ...rest } = c.engine ?? { kind: c.agent };
	const next = model.trim();
	return { ...rest, kind: engineKindOf(c), ...(next ? { model: next } : {}) };
}
