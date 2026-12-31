import { listen } from "@tauri-apps/api/event";
import { toast } from "@codeatlasdev/ui";
import { marked } from "#lib/shell/notice.svelte.ts";
import { api, errText, type ProjectView, type WorktreeProgress } from "#lib/api.ts";
import { stash, unstash } from "#lib/stores/goneStash.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { readyLine } from "#lib/worktreeTiming.ts";
import { m } from "#lib/i18n/m.ts";

interface Creation {
	id: string;
	repoId: string;
	name: string;
	step: WorktreeProgress["step"];
	message: string;
}

interface CreateRequest {
	repoId: string;
	name?: string;
	base?: string;
	branch?: string;
	runSetup?: boolean;
	pr?: number;
	/** Agent to launch in the new worktree (`blank` = plain terminal). */
	agent?: string;
	prompt?: string;
}

/** Called after a worktree is created with an agent requested (wired by the agents module). */
export const hooks: {
	launchAgent?: (worktreeId: string, agent: string, prompt?: string) => Promise<unknown>;
} = {};

class Worktrees {
	creations = $state<Record<string, Creation>>({});
	/** Being deleted: the stack goes down and the archive hook runs (up to 120 s) while the row is still there. */
	removing = $state<Record<string, boolean>>({});
	newDialog = $state<{ open: boolean; repoId: string | null }>({ open: false, repoId: null });

	/** Mirror registry entries into the workspace model. */
	sync(projects: ProjectView[]) {
		const ids = new Set(projects.map((p) => p.id));
		const back = projects.filter((p) => ws.doc.gone[p.id]).map((p) => p.id);
		if (back.length) unstash(ws.doc, back);
		for (const p of projects) {
			const prev = ws.worktree(p.id);
			ws.upsertWorktree({
				id: p.id,
				repoId: p.parent ?? p.id,
				path: p.root,
				branch: p.branch ?? prev?.branch ?? "",
				baseRef: prev?.baseRef ?? "",
				name: p.parent ? (prev?.name ?? p.root.split("/").pop() ?? p.id) : p.name,
				isMain: !p.parent,
				archived: prev?.archived ?? false,
				pinned: p.pinned,
				unread: prev?.unread ?? false,
				portOffset: p.port_offset,
				createdAt: prev?.createdAt ?? Date.now(),
				lastActivityAt: prev?.lastActivityAt ?? Date.now(),
				linkedPr: prev?.linkedPr,
				agent: prev?.agent,
				hostId: p.host ?? undefined,
				computer: p.computer,
				plain: p.kind === "folder",
			});
			// "Use as project" (or a folder gaining a `.git`) turns a plain folder into a project: it gets its Panel now.
			if (prev?.plain && p.kind !== "folder" && ws.doc.layouts[ws.home(p.id)]) ws.ensurePanel(p.id);
		}
		const left = ws.doc.worktrees.filter((w) => !ids.has(w.id)).map((w) => w.id);
		if (!left.length) return;
		stash(ws.doc, left);
		for (const id of left) ws.removeWorktree(id);
	}

	/** Register `repoId`'s worktrees made outside Atlas (`git worktree add`, an agent mid-session). */
	async importNow(repoId: string): Promise<void> {
		// A project git cannot list (a plain folder, an offline host) has nothing to import.
		if (await api.worktreesImport(repoId).catch(() => 0)) await store.refresh();
	}

	/** Create and select a worktree; resolves with its id once git is done. */
	/** `terminal: false`: the caller puts its own tab there, so no empty terminal opens. */
	async create(req: CreateRequest, open: { terminal?: boolean } = {}): Promise<string | undefined> {
		const { promise, resolve } = Promise.withResolvers<string | undefined>();
		let creationId = "";
		const early: WorktreeProgress[] = [];
		const handle = async (p: WorktreeProgress) => {
			const c = this.creations[creationId];
			if (c) {
				c.step = p.step;
				c.message = p.message ?? "";
			}
			if (p.step === "error") {
				off();
				delete this.creations[creationId];
				toast.error(p.message ?? m.shell_toasts_worktree_failed());
				resolve(undefined);
			} else if (p.step === "done" && p.worktree) {
				off();
				delete this.creations[creationId];
				resolve(await this.finish(p, req, open.terminal ?? true));
			}
		};
		const off = await listen<WorktreeProgress>("worktree://progress", (e) => {
			if (!creationId) early.push(e.payload);
			else if (e.payload.creation_id === creationId) void handle(e.payload);
		});
		try {
			creationId = (await api.worktreeCreate(req)).creation_id;
		} catch (e) {
			off();
			toast.error(errText(e));
			return undefined;
		}
		this.creations[creationId] = {
			id: creationId,
			repoId: req.repoId,
			name: req.name || "new worktree",
			step: "fetch",
			message: "",
		};
		early.filter((p) => p.creation_id === creationId).forEach((p) => void handle(p));
		return promise;
	}

	private async finish(p: WorktreeProgress, req: CreateRequest, terminal: boolean): Promise<string> {
		const w = p.worktree!;
		await store.refresh();
		this.sync(store.projects);
		const wt = ws.worktree(w.id);
		if (wt) {
			wt.name = w.name;
			wt.baseRef = w.base;
			wt.linkedPr = w.linkedPr ?? undefined;
			wt.agent = req.agent && req.agent !== "blank" ? req.agent : undefined;
		}
		store.selected = w.id;
		ws.select(w.id);
		const setupTab = p.setup
			? await ws.newTerminal(w.id, { argv: p.setup.argv, env: p.setup.env, label: "Setup" })
			: undefined;
		this.report(p.seed, setupTab?.pty ?? null);
		if (req.agent && req.agent !== "blank" && hooks.launchAgent)
			await hooks.launchAgent(w.id, req.agent, req.prompt);
		else if (!p.setup && terminal) await ws.newTerminal(w.id);
		return w.id;
	}

	/** Toast how long seeding and the Setup command took (the setup time arrives when its terminal exits). */
	private report(seed: WorktreeProgress["seed"], setupPty: string | null) {
		if (!setupPty) {
			const line = readyLine(seed, null);
			if (line) toast.info(line);
			return;
		}
		const started = performance.now();
		const stop = $effect.root(() => {
			$effect(() => {
				if (!(setupPty in ws.exited)) return;
				const line = readyLine(seed, Math.round(performance.now() - started));
				if (line) toast.info(line);
				queueMicrotask(() => stop());
			});
		});
	}

	async remove(id: string, force = false) {
		this.removing[id] = true;
		try {
			const r = await api.worktreeRemove(id, force);
			ws.removeWorktree(id);
			if (store.selected === id) store.selected = null;
			await store.refresh();
			if (r.preserved_branch) toast.info(m.shell_toasts_branch_preserved({ branch: r.preserved_branch }));
			else marked("removed").success(m.shell_toasts_worktree_deleted());
		} catch (e) {
			toast.error(errText(e));
		} finally {
			delete this.removing[id];
		}
	}
}

export const worktrees = new Worktrees();
store.importWorktrees = (id) => worktrees.importNow(id);
