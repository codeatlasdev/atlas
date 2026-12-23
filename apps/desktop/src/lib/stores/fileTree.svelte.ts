import type { FsEntry } from "#lib/host.ts";

/** What the Files panel knows of one worktree. */
export interface FileTree {
	root: string;
	/** Listed folders by path relative to `root` ("" is the root itself). */
	children: Record<string, FsEntry[]>;
	expanded: Record<string, boolean>;
	/** Why the root could not be listed, while there is nothing to show instead. */
	error: string;
}

// A plain map of `$state` objects, like `searchState`: the first read of a worktree happens inside `$derived`.
const trees: Record<string, FileTree> = {};

/** The tree of `worktreeId`, kept while the panel is hidden; a worktree that moved starts over. */
export function fileTree(worktreeId: string, root: string): FileTree {
	if (trees[worktreeId]?.root !== root) {
		const created = $state<FileTree>({ root, children: {}, expanded: { "": true }, error: "" });
		trees[worktreeId] = created;
	}
	return trees[worktreeId]!;
}
