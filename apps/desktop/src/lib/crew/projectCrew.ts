/**
 * Who works on each repository, over every connected crew server: the join between a project of the app
 * (`ProjectView.keys`) and the crewmates and groups that hostd says work on the same repository. Keys are made by
 * hostd and Tauri (`atlas_core::repo::key`); this only compares them, so an older crew server, which sends none,
 * contributes nothing.
 */
import type { ProjectView } from "#lib/api.ts";
import type { ServerEntry } from "#lib/stores/crew.svelte.ts";

/** A crewmate or a group of one server. */
export interface CrewRef {
	/** `ServerEntry.key`. */
	hostKey: string;
	id: string;
}

export interface ProjectCrew {
	crewmates: CrewRef[];
	groups: CrewRef[];
}

type Server = Pick<ServerEntry, "key" | "crewmates" | "groups">;

/** Repository key → who works on it. */
export function crewByKey(servers: readonly Server[]): Map<string, ProjectCrew> {
	const map = new Map<string, ProjectCrew>();
	const at = (key: string) => {
		let crew = map.get(key);
		if (!crew) map.set(key, (crew = { crewmates: [], groups: [] }));
		return crew;
	};
	for (const server of servers) {
		for (const c of server.crewmates)
			if (c.project_key) at(c.project_key).crewmates.push({ hostKey: server.key, id: c.id });
		for (const g of server.groups ?? []) {
			for (const key of new Set(g.projectKeys)) at(key).groups.push({ hostKey: server.key, id: g.id });
		}
	}
	return map;
}

/** The crew of one project: everybody on any of its repositories, each once. */
export function crewOfProject(
	project: Pick<ProjectView, "keys">,
	byKey: ReadonlyMap<string, ProjectCrew>,
): ProjectCrew {
	const found: ProjectCrew = { crewmates: [], groups: [] };
	const seen = new Set<string>();
	const add = (into: CrewRef[], kind: string, refs: readonly CrewRef[]) => {
		for (const ref of refs) {
			const once = JSON.stringify([kind, ref.hostKey, ref.id]);
			if (seen.has(once)) continue;
			seen.add(once);
			into.push(ref);
		}
	};
	for (const key of project.keys ?? []) {
		const crew = byKey.get(key);
		if (!crew) continue;
		add(found.crewmates, "crewmate", crew.crewmates);
		add(found.groups, "group", crew.groups);
	}
	return found;
}
