/**
 * Owns: which crewmates and crew groups belong to one project of this computer. Pure.
 *
 * A project is told apart by its repository (`host/owner/name`). Today the two sides spell it differently, so both are
 * normalized here; when the app receives one key per repository (`ProjectView.keys`, `Crewmate.project_key`), only
 * this file changes.
 */
import type { Crewmate } from "#lib/crew.ts";
import type { CrewGroup } from "#lib/crew/groups.ts";

export interface CrewRef {
	hostKey: string;
	id: string;
}

export interface ProjectCrew {
	crewmates: CrewRef[];
	groups: CrewRef[];
}

/** `git@github.com:Acme/shop.git`, `https://github.com/acme/shop` and `github.com/acme/shop` are one repository. */
export function repoKey(url: string | null | undefined): string | null {
	if (!url) return null;
	const bare = url
		.trim()
		.replace(/^[a-z][a-z0-9+.-]*:\/\//i, "")
		.replace(/^[^/@]*@/, "")
		// `host:owner/name` (scp form) and `host:22/owner/name` (a port).
		.replace(/^([^/:]+):(\d+\/)?/, "$1/")
		.replace(/\/+$/, "")
		.replace(/\.git$/i, "")
		.toLowerCase();
	return bare.includes("/") ? bare : null;
}

interface Server {
	key: string;
	crewmates: readonly Pick<Crewmate, "id" | "project" | "group">[];
	groups?: readonly Pick<CrewGroup, "id" | "projects">[];
}

export function crewOfProject(
	project: { root: string; key: string | null },
	servers: readonly Server[],
): ProjectCrew {
	const same = (url: string | undefined) => !!project.key && repoKey(url) === project.key;
	const out: ProjectCrew = { crewmates: [], groups: [] };
	for (const h of servers) {
		const groups = new Set((h.groups ?? []).filter((g) => g.projects.some(same)).map((g) => g.id));
		for (const id of groups) out.groups.push({ hostKey: h.key, id });
		for (const c of h.crewmates) {
			const p = c.project;
			// A path is only a path of this computer on its own hostd.
			const mine = p
				? p.kind === "git"
					? same(p.url)
					: h.key === "" && p.path === project.root
				: !!c.group && groups.has(c.group);
			if (mine) out.crewmates.push({ hostKey: h.key, id: c.id });
		}
	}
	return out;
}
