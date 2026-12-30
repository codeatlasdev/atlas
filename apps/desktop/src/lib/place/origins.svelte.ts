/**
 * Owns: the repository of each project of this computer, read once per project and only when there is a crew to match
 * it with (alone, opening a project asks nothing more than before).
 */
import { projectName } from "#lib/crew/projectRef.ts";
import { invoke } from "@tauri-apps/api/core";
import type { ProjectView } from "#lib/api.ts";
import { crewOfProject, repoKey, type ProjectCrew } from "#lib/place/projectCrew.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { store } from "#lib/stores/projects.svelte.ts";

const urls = $state<Record<string, string | null>>({});
const asked = new Set<string>();

/** Read the origin of each main checkout not read yet (not over SSH: its folder is not on this computer). */
export function loadOrigins(projects: readonly ProjectView[]): void {
	for (const p of projects) {
		if (p.parent || p.host || p.missing || asked.has(p.id)) continue;
		asked.add(p.id);
		void invoke<{ url: string | null }>("project_git_info", { path: p.root })
			.then((i) => (urls[p.id] = i.url))
			// Asked again the next time it is wanted.
			.catch(() => asked.delete(p.id));
	}
}

/** Whether it is known which repository `p` is, or there is nothing to read. */
export const originRead = (p: ProjectView): boolean => !!(p.host || p.missing) || p.id in urls;

export const crewOf = (p: ProjectView): ProjectCrew =>
	crewOfProject({ root: p.root, key: repoKey(urls[p.id] ?? p.last_remote) }, crew.servers);

/** The project of this computer a crewmate takes part in, else what its own record names. */
export function projectOfMate(hostKey: string, id: string): string {
	const found = store.sorted.find(
		(p) => !p.parent && crewOf(p).crewmates.some((c) => c.hostKey === hostKey && c.id === id),
	);
	const mate = crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === id);
	return found?.name ?? projectName(mate?.project) ?? "";
}

/** The crewmates that take part in one of this computer's projects, as `crewmateKey`s. */
export function crewInProjects(): Set<string> {
	return new Set(
		store.sorted
			.filter((p) => !p.parent)
			.flatMap((p) => crewOf(p).crewmates.map((c) => crewmateKey(c.hostKey, c.id))),
	);
}
