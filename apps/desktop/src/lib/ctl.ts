import { toast } from "@codeatlasdev/ui";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openFile } from "#lib/stores/files.svelte.ts";
import { errText } from "#lib/api.ts";
import { dirOf, relativeTo, routeOpen } from "#lib/openPath.ts";
import { requestCloseLoose } from "#lib/shell/closeTab.ts";
import { loose } from "#lib/stores/loose.svelte.ts";

// These getters resolve through window.__atlasCtlStores (set by shell/session.svelte.ts)
// so ctl.ts works regardless of which module instance calls it.
interface CtlStores {
	ws: typeof import("#lib/stores/workspace.svelte.ts").ws;
	store: typeof import("#lib/stores/projects.svelte.ts").store;
	agents: typeof import("#lib/stores/agents.svelte.ts").agents;
	worktrees: typeof import("#lib/stores/worktrees.svelte.ts").worktrees;
	api: typeof import("#lib/api.ts").api;
	host: typeof import("#lib/host.ts").host;
}
export function live(): CtlStores {
	const s = (window as Window & { __atlasCtlStores?: CtlStores }).__atlasCtlStores;
	if (!s) throw new Error("Atlas Desktop stores not ready (window not mounted yet)");
	return s;
}

export type Args = Record<string, unknown>;

export async function waitFor<T>(check: () => T | undefined, timeoutS: number): Promise<T> {
	const end = Date.now() + timeoutS * 1000;
	for (;;) {
		const v = check();
		if (v !== undefined) return v;
		if (Date.now() > end) throw new Error("timeout");
		await new Promise((r) => setTimeout(r, 250));
	}
}

/** Register the project containing `path` (no atlas.yaml needed; Rust resolves the root) and show it. */
export async function openProject(path: string): Promise<{ id: string; root: string }> {
	const p = await live().api.add(path);
	await live().store.refresh();
	live().store.selected = p.id;
	live().ws.view = "worktree";
	live().ws.select(p.id);
	return { id: p.id, root: p.root };
}

/**
 * `atlas <path>` / `path_open` / Finder / a drop: a folder opens as a project (or a plain folder), a file opens in the
 * editor of the project that contains it, and a loose text file (no project above it, not in a folder you added) opens
 * in the light editor with nothing registered (`routeOpen`).
 */
export async function openPath(path: string, line?: number, col?: number) {
	const plan = await live().api.locate(path);
	if (routeOpen(plan, path) === "light-editor") {
		loose.open(path, line);
		return { id: null, root: plan.root, path, standalone: true };
	}
	const proj = await openProject(plan.root);
	const rel = relativeTo(proj.root, path);
	const stat = rel
		? await live()
				.host.fsStat(path)
				.catch(() => null)
		: null;
	if (!rel || stat?.kind !== "file") return { id: proj.id, root: proj.root, path: null };
	openFile(proj.id, rel, line, col);
	return { id: proj.id, root: proj.root, path: rel };
}

/**
 * "Open folder" / "Open as project" on a loose file: its folder joins the sidebar (a plain folder, or a project with
 * `asProject`) and the file continues there, in the full editor.
 */
export async function openLooseInFolder(path: string, asProject: boolean) {
	const proj = await openProject(dirOf(path));
	if (asProject) {
		await live().api.promote(proj.id);
		await live().store.refresh();
		void live().store.loadConfig(proj.id);
	}
	await requestCloseLoose([path]);
	const rel = relativeTo(proj.root, path);
	if (rel) openFile(proj.id, rel);
	return proj;
}

/** Open what a launch asked for (`atlas-desktop <path>`, a second launch): the queue is drained once the stores are loaded. */
async function drainOpenRequests() {
	const reqs = await invoke<{ path: string }[]>("open_pending");
	if (!reqs.length) return;
	const stores = () => (window as Window & { __atlasCtlStores?: CtlStores }).__atlasCtlStores;
	await waitFor(() => (stores()?.store.loaded && stores()?.ws.loaded ? true : undefined), 60);
	for (const r of reqs) {
		try {
			await openPath(r.path);
		} catch (err) {
			toast.error(`Cannot open ${r.path}: ${errText(err)}`);
		}
	}
}

/**
 * An invite link a launch or the system handed over (`atlas://crew/join?...`, #1313): the join sheet reads it. The sheet
 * and the crew code behind it load on the first one.
 */
async function drainInviteLinks() {
	const links = await invoke<string[]>("invite_links_pending");
	if (!links.length) return;
	const { joinSheet } = await import("#lib/crew/invite/joinSheetState.svelte.ts");
	// Several links at once is one person pressing a link twice: the last one is the one they want.
	joinSheet.show(links[links.length - 1]);
}

/** An invite that waited for an update (the sheet said so) opens again once this version runs. */
async function resumeInvite() {
	let pending: string | null = null;
	try {
		pending = localStorage.getItem("atlas.invite.pending");
	} catch {
		return;
	}
	if (!pending) return;
	const { joinSheet } = await import("#lib/crew/invite/joinSheetState.svelte.ts");
	joinSheet.resume();
}

/** Serve `atlas work|term|app|project|path` requests forwarded by ctl.rs, and path opens from launches. */
export async function startCtl() {
	const stopOpen = await listen("open://request", () => void drainOpenRequests());
	const stopInvite = await listen("open://invite", () => void drainInviteLinks().catch(() => {}));
	void drainInviteLinks().catch(() => {});
	void resumeInvite().catch(() => {});
	// A cold start queued its path before the page existed.
	void drainOpenRequests().catch(() => {});
	const stopCtl = await listen<{ id: number; cmd: string; args: Args }>("ctl://request", async (e) => {
		const { id, cmd, args } = e.payload;
		try {
			const { handlers } = await import("#lib/ctlCommands.ts");
			const h = handlers[cmd];
			if (!h) throw new Error(`unknown command ${cmd}`);
			const value = await h(args ?? {});
			await invoke("ctl_reply", { id, ok: true, value: value ?? null });
		} catch (err) {
			await invoke("ctl_reply", {
				id,
				ok: false,
				value: err instanceof Error && "machine" in err ? err.machine : errText(err),
			});
		}
	});
	return () => {
		stopOpen();
		stopInvite();
		stopCtl();
	};
}
