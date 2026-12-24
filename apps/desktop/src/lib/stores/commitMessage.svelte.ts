import { listen } from "@tauri-apps/api/event";
import { toast } from "@codeatlasdev/ui";
import { git, errText } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";
import {
	applyEvent,
	commitErrorText,
	idle,
	parseEvent,
	startState,
	type CommitRun,
	type ProviderState,
} from "#lib/commitMessage.ts";
import { updates } from "#lib/stores/updates.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import type { CommitDraft } from "#lib/stores/workspaceTypes.ts";

/** Per worktree: the commit box's draft (in the workspace file) and the run of "generate the commit message". */
class CommitMessages {
	runs = $state<Record<string, CommitRun>>({});
	provider = $state<ProviderState>({ state: "ready" });

	run(worktreeId: string): CommitRun {
		return this.runs[worktreeId] ?? idle();
	}

	draft(worktreeId: string): CommitDraft {
		return ws.doc.commitDrafts[worktreeId] ?? { message: "", instruction: "" };
	}

	write(worktreeId: string, patch: Partial<CommitDraft>) {
		const next = { ...this.draft(worktreeId), ...patch };
		if (next.message || next.instruction) ws.doc.commitDrafts[worktreeId] = next;
		else delete ws.doc.commitDrafts[worktreeId];
	}

	async loadProvider() {
		this.provider = await git.commitMsgProvider().catch(() => this.provider);
	}

	/** Start (or restart) a run. With no provider, opens Settings → Git instead of failing. */
	async generate(worktreeId: string, instruction?: string) {
		if (this.run(worktreeId).phase === "running") return;
		await this.loadProvider();
		if (this.provider.state === "none") {
			toast.info(m.git_commit_pick_agent());
			updates.show("git");
			return;
		}
		let request: string;
		try {
			request = await git.commitMsgGenerate(worktreeId, instruction);
		} catch (e) {
			const reason = errText(e);
			if (reason === "no_provider") {
				this.provider = { state: "none" };
				toast.info(m.git_commit_pick_agent());
				updates.show("git");
			} else toast.error(commitErrorText(reason));
			return;
		}
		this.runs[worktreeId] = startState(request);
		const off = await listen<unknown>(`commit-msg://${request}`, (e) => {
			let ev;
			try {
				ev = parseEvent(e.payload);
			} catch (err) {
				toast.error(errText(err));
				return;
			}
			const next = applyEvent(this.run(worktreeId), ev, request);
			this.runs[worktreeId] = next;
			if (ev.kind === "chunk" || ev.kind === "done") this.write(worktreeId, { message: next.text });
			if (ev.kind === "error") toast.error(commitErrorText(ev.message));
			if (next.phase === "idle") off();
		});
	}

	async cancel(worktreeId: string) {
		const r = this.run(worktreeId);
		if (r.phase === "running") await git.commitMsgCancel(r.request);
	}
}

export const commitMessages = new CommitMessages();

/** The `git::GenerateCommitMessage` command: the selected worktree, from wherever it is invoked. */
export function generateForSelected() {
	const w = ws.selected;
	if (w) void commitMessages.generate(w.id);
}
