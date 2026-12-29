/**
 * Owns: what an empty chat reads about its folder, from what the app already keeps: the shared git status feed (no new
 * polling), the runner's services and log, and the pull request when one is known.
 */
import { git, type GitStatus } from "#lib/api.ts";
import { explainingLines } from "#lib/panel/overview.ts";
import { problemText } from "#lib/panel/serviceState.ts";
import { gitStatus } from "#lib/stores/gitStatus.ts";
import { pr } from "#lib/stores/pr.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { readCopy } from "./cache.ts";
import { readNumstat, type Folder } from "./facts.ts";

export class FolderFacts {
	status = $state<GitStatus | null>(null);
	numstat = $state<NonNullable<Folder["numstat"]>>({});
	/** Git has answered, or said it cannot. */
	settled = $state(false);
	/** Stops watching. */
	readonly stop: () => void;
	#worktree: string;
	#latest: GitStatus | undefined;

	constructor(worktreeId: string) {
		this.#worktree = worktreeId;
		this.stop = gitStatus.watch(worktreeId, ws.worktree(worktreeId)?.path ?? "", {
			status: (s) => void this.#took(s),
			error: () => (this.settled = true),
		});
	}

	async #took(status: GitStatus) {
		this.#latest = status;
		if (status.entries.length) {
			const r = await git
				.run(this.#worktree, ["diff", "--numstat", "--no-renames", "-z", "HEAD"])
				.catch(() => null);
			// A newer status came while the lines were counted: that one says it.
			if (this.#latest !== status) return;
			this.numstat = r?.code === 0 ? readNumstat(r.stdout) : {};
		}
		this.status = status;
		this.settled = true;
	}

	get failed(): Folder["failed"] {
		const live = store.live[this.#worktree];
		const s = live?.services.find((s) => s.state === "failed");
		if (!s) return;
		void live!.logRev;
		const line = explainingLines(store.logs(this.#worktree).items, [s.name])[s.name];
		return { name: s.name, line: line ?? problemText(s) };
	}

	get pr(): Folder["pr"] {
		return pr.views[this.#worktree];
	}
}

/** What a past conversation was about, when this window knows: its tab's title, else the kept copy's last words. */
export function chatWords(id: string, engine: string): string | undefined {
	const label = ws.doc.tabs.find((t) => t.conversation === id)?.label;
	if (label && label !== engine) return label;
	const prompt = readCopy(localStorage, id)?.lines.findLast((l) => l.prompt)?.prompt;
	return (prompt as { text?: string } | undefined)?.text?.trim().split("\n")[0];
}
