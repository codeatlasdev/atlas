/** Where an agent works, from the checkout hostd saw it act in (`AgentStatus.work_dir`). */

interface Place {
	/** The worktree it works in; null when the checkout is not one Atlas lists (`folder` then names it). */
	worktreeId: string | null;
	/** It works somewhere other than the worktree its tab is in. */
	moved: boolean;
	folder?: string;
}

/** `/private/tmp/x/` and `/tmp/x` are one folder on macOS. */
const norm = (p: string) => p.replace(/^\/private(?=\/)/, "").replace(/(?<=.)\/+$/, "");

export function agentPlace(
	tab: { worktreeId: string },
	workDir: string | null | undefined,
	worktrees: { id: string; path: string; hostId?: string }[],
): Place {
	const home = { worktreeId: tab.worktreeId, moved: false };
	if (!workDir) return home;
	const dir = norm(workDir);
	const host = worktrees.find((w) => w.id === tab.worktreeId)?.hostId;
	// `work_dir` is a checkout root: the worktree with that very folder, never one that merely contains it.
	const hit = worktrees.find((w) => w.hostId === host && norm(w.path) === dir);
	if (!hit) return { worktreeId: null, moved: true, folder: workDir };
	return { worktreeId: hit.id, moved: hit.id !== tab.worktreeId };
}
