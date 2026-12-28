/**
 * Owns: the engine and effort of a crewmate as the chat's picker shows them, and the change a choice makes to the
 * crewmate's settings. Only what the crew lets be set: an engine the server has ready, a level the engine takes. A crew
 * server lists no models: the one set (typed in the profile) is shown. Pure.
 */
import type { Engine, Selection } from "#lib/chat/picker.ts";
import { builtinAgent } from "#lib/agentRegistry.ts";
import type { Crewmate, CrewmateEngine } from "#lib/crew.ts";
import { engineKindOf, engineWith, thinkingLevels } from "#lib/crew/profile/engine.ts";
import { m } from "#lib/i18n/m.ts";

const modelOf = (c: Crewmate): string => c.engine?.model ?? c.engine?.effective?.model ?? "";

/** `ready`: the engines the server can run now. A remote AG-UI engine is set up in settings: no picker. */
export function crewPicker(
	crewmate: Crewmate,
	ready: readonly string[],
): { engines: Engine[]; selection: Selection } | undefined {
	const kind = engineKindOf(crewmate);
	if (!builtinAgent(kind)) return undefined;
	const model = modelOf(crewmate);
	const efforts = thinkingLevels(crewmate).map((id) => ({ id, name: id }));
	const engines = [...new Set([kind, ...ready])].map((id): Engine => {
		const own = id === kind;
		const modelId = own ? model : "";
		return {
			id,
			name: builtinAgent(id)?.label ?? id,
			state: "ready",
			models: [
				{
					id: modelId,
					name: modelId || m.crew_profile_model_placeholder(),
					...(own && efforts.length ? { efforts } : {}),
				},
			],
		};
	});
	const effort = crewmate.engine?.thinking ?? crewmate.engine?.effective?.thinking;
	return { engines, selection: { engine: kind, model, ...(effort ? { effort } : {}) } };
}

/** The `crewmate_update` of a choice; `undefined` when it changes nothing. */
export function pickerChange(
	crewmate: Crewmate,
	next: Selection,
): { agent: string; engine: CrewmateEngine } | { engine: CrewmateEngine } | undefined {
	// Another engine starts from its own defaults: the model and level of the old one mean nothing to it.
	if (next.engine !== engineKindOf(crewmate)) return { agent: next.engine, engine: { kind: next.engine } };
	const held = crewmate.engine?.thinking ?? crewmate.engine?.effective?.thinking;
	if (next.effort === held) return undefined;
	return { engine: engineWith(crewmate, { thinking: next.effort }) };
}
