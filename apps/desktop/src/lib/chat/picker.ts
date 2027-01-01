/**
 * Owns: the data of the engine and model picker (contract, amendment 1 §A). Pure. Lists come from the engine installed on
 * the host; what an engine can do is in these fields and nowhere else: the picker never asks an engine's name.
 */

export interface Model {
	id: string;
	name: string;
	/** The model this entry runs, when it is a pointer to another ("Default"). */
	resolved?: string;
	/** Effort steps the model takes, weakest first, already named in words. Absent: it has none. */
	efforts?: { id: string; name: string }[];
	/** It has a fast mode. */
	fast?: boolean;
}

export interface Engine {
	/** The id its logo is registered under. */
	id: string;
	name: string;
	version?: string;
	state: "ready" | "loading" | "missing" | "signed_out" | "failed";
	models: Model[];
	/** The permission modes of a new chat of it, and the one it starts in; absent when only a running one knows. */
	modes?: string[];
	mode?: string;
}

export interface Selection {
	engine: string;
	model: string;
	effort?: string | undefined;
	fast?: boolean | undefined;
}

export interface Choice {
	engine: Engine;
	model: Model;
	/** Two models of the list share the name: the id tells them apart. */
	showId: boolean;
}

/** The models on show: of the engine picked in the rail, or of every engine while something is searched. */
export function choices(engines: readonly Engine[], rail: string, query: string): Choice[] {
	const words = query.toLowerCase().split(/\s+/).filter(Boolean);
	const list = engines
		.filter(
			(e) =>
				e.state !== "missing" &&
				e.state !== "signed_out" &&
				e.state !== "failed" &&
				(words.length || e.id === rail),
		)
		.flatMap((engine) => engine.models.map((model) => ({ engine, model })))
		.filter(({ engine, model }) => {
			const text = `${engine.name} ${model.name} ${model.id}`.toLowerCase();
			return words.every((w) => text.includes(w));
		});
	const names = new Map<string, number>();
	for (const c of list) names.set(c.model.name, (names.get(c.model.name) ?? 0) + 1);
	return list.map((c) => ({ ...c, showId: names.get(c.model.name)! > 1 }));
}

/** "claude-opus-5-6" as a person says it, "Claude Opus 5.6"; `undefined` for an id that does not read that way. */
export function humanModel(id: string): string | undefined {
	const [, family, major, minor] = /^claude-([a-z]+)-(\d+)(?:-(\d{1,2}))?(?:-\d{8})?$/.exec(id) ?? [];
	if (!family) return;
	return `Claude ${family[0]!.toUpperCase()}${family.slice(1)} ${major}${minor ? `.${minor}` : ""}`;
}

/** The entry that is chosen. No choice said yet: the engine's own default, when its list names one. */
export function chosen(models: readonly Model[], selected: string): Model | undefined {
	if (!selected) return models.find((x) => x.id === "default");
	// An engine may report the model it runs by the id an entry points to.
	return models.find((x) => x.id === selected) ?? models.find((x) => x.resolved === selected);
}

/** The words of the model button: the model that runs, by its human name. */
export function modelLabel(models: readonly Model[], selected: string): string | undefined {
	const entry = chosen(models, selected);
	const runs = entry?.resolved && entry.resolved !== entry.id ? entry.resolved : undefined;
	const human = humanModel(runs ?? entry?.id ?? selected);
	if (human) return human;
	if (!runs) return entry?.name;
	return models.find((x) => x !== entry && (x.id === runs || x.resolved === runs))?.name ?? runs;
}

/** Choosing `model`: effort and speed stay when it takes them. */
export function select(held: Selection, engine: Engine, model: Model): Selection {
	const effort = model.efforts?.find((e) => e.id === held.effort)?.id;
	return {
		engine: engine.id,
		model: model.id,
		...(effort ? { effort } : {}),
		...(model.fast && held.fast ? { fast: true } : {}),
	};
}
