/**
 * Owns: where a door that starts work starts it (a chat, an agent, a terminal, a worktree): the project of `id` on the
 * computer `Run on` chose. Every door asks here, so none of them starts on this computer on its own.
 */
import { toast } from "@codeatlasdev/ui";
import { api } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { load } from "./actions.ts";
import { computers } from "./computers.svelte.ts";
import { cannotStart, choiceKey, runOn, type Remembered } from "./runOn.ts";

/** The id to start in, selected when it is not `id`; undefined after saying why nothing starts. */
export async function startIn(id: string): Promise<string | undefined> {
	if (!computers.ready) await load();
	if (!computers.ready) {
		// Where the chosen computer is cannot be known: with a choice made, this one does not stand in for it.
		const project = store.projects.find((p) => p.id === id);
		if (!project) return id;
		const kept = await api.settings().then(
			(s) => (s.runOn ?? {}) as Partial<Remembered>,
			() => null,
		);
		// With the settings unread too, no choice can be ruled out.
		if (kept && !kept.computer?.[choiceKey(project)]) return id;
		return void toast.error(m.computers_run_unread({ error: computers.error ?? "" }));
	}
	const r = runOn(id, store.projects, computers.list, computers.remembered, Date.now());
	const problem = cannotStart(r);
	if (problem) return void toast.error(problem);
	const there = r.chosen?.project?.id ?? id;
	if (there !== id) {
		store.selected = there;
		ws.select(there);
	}
	return there;
}
