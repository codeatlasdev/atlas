/** Owns: what the result card of a project chat can do with its worktree: the app's own review, commit and editor. */
import { git } from "#lib/api.ts";
import type { FinishPlace } from "#lib/chat/finishPlace.ts";
import { openPreview } from "#lib/stores/browser.svelte.ts";
import { showLeftPanel } from "#lib/stores/docks.svelte.ts";
import { openDiff, openFile } from "#lib/stores/files.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";

export function finishOf(worktree: () => string, last: () => string | undefined): FinishPlace {
	return {
		latest: (turn) => turn === last(),
		services: () =>
			(store.live[worktree()]?.services ?? []).flatMap((s) =>
				s.state === "running" && s.url ? [{ name: s.name, url: s.url }] : [],
			),
		open: (url) => void openPreview(worktree(), url),
		review: () => openDiff(worktree()),
		// Commit is Source Control's: its message box, its identity form, its hooks.
		commit: () => showLeftPanel("scm"),
		openFile: (path) => openFile(worktree(), path),
		diff: async (path) => {
			const both = await Promise.all([git.diff(worktree(), "staged"), git.diff(worktree(), "working")]);
			const files = both.flatMap((d) => d.files);
			const exact = files.filter((f) => f.path === path);
			// The chat may run in a folder inside the repository: its paths are the ends of git's.
			return exact.length ? exact : files.filter((f) => f.path.endsWith(`/${path}`));
		},
	};
}
