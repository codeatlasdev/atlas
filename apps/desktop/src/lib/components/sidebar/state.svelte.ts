/** Sidebar UI state shared by its rows: filter text, expansion, multi-select, delete confirmation. */

import { store } from "#lib/stores/projects.svelte.ts";
import { worktrees } from "#lib/stores/worktrees.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import type { OpenRow } from "#lib/stores/openAgents.ts";
import { childrenOf, matches } from "./model.ts";
import type { ProjectView } from "#lib/api.ts";

class SidebarState {
	filter = $state("");
	/** ⌘-clicked worktree lines of the project's page, for bulk delete. */
	multi = $state<Record<string, boolean>>({});
	/** Other projects that show everything open in them; closed, only what waits or works. */
	openRepos = $state<Record<string, boolean>>({});
	deleteIds = $state<string[]>([]);
	deleteForce = $state(false);

	/** The "Not used lately" and "Not found" groups, collapsed by default. */
	openGroups = $state<Record<"unused" | "gone", boolean>>({ unused: false, gone: false });

	/** Children of a repo that are on disk, pinned first, unfiltered (gone ones sit in their own group). */
	kids = (repoId: string) => childrenOf(store.sorted, repoId).filter((p) => !p.missing);

	/** A project passes by its own name or folder; its rows pass by their own words. */
	matchesProject = (p: ProjectView) => matches(this.filter, p.name, p.root, p.branch);

	/** Rows pass by name, branch, worktree name and folder. */
	matchesRow = (r: OpenRow) => {
		const w = ws.worktree(r.at);
		return matches(this.filter, r.name, r.branch, w?.name, w?.path);
	};

	askDelete(ids: string[]) {
		this.deleteIds = ids.filter(
			(id) => !worktrees.removing[id] && store.projects.find((p) => p.id === id)?.parent,
		);
		this.deleteForce = false;
	}
}

export const sidebar = new SidebarState();
