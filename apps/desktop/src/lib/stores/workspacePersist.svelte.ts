/** Workspace persistence: load the saved doc, autosave it (debounced), follow hostd events. */

import { host } from "#lib/host.ts";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { errors } from "#lib/errors/errors.svelte.ts";
import { hostTextLoaded, parseWire } from "#lib/hostText.ts";
import { m } from "#lib/i18n/m.ts";
import { restToAsk } from "#lib/stores/windows.ts";
import { emptyDoc, type Doc } from "#lib/stores/workspaceTypes.ts";
import { docSerializer } from "#lib/stores/workspaceSnapshot.ts";

const SAVE_DEBOUNCE_MS = 300;
/** The notice stays long enough to read a path. */
const NOTICE_MS = 15_000;

/** `workspace::Recovered` (crates/atlas-desktop/src/workspace.rs): a workspace.json that could not be used. `kept` is
 * where its bytes are now; null means it is still at `path` and must not be saved over (`newer`: a newer Atlas wrote it). */
interface Recovered {
	path: string;
	kept: string | null;
	error: string | null;
	newer?: boolean;
}

/** `workspace::WorkspaceLoad`. */
interface WorkspaceLoad {
	doc: Doc | null;
	recovered: Recovered | null;
}

/** What persistence needs from the store (its reactive doc and host-sync state). */
interface Target {
	doc: Doc;
	loaded: boolean;
	ptyEvent(e: { ev: string; pty?: string; title?: string; code?: number | null }): void;
	hostError: string | null;
	ptysKnown: boolean;
	syncPtys(): Promise<void>;
}

export class WorkspacePersist {
	/** The autosave is running. False after a load that left an unusable file in place: this session never writes over it. */
	saving = false;
	#saveTimer: number | undefined;
	#unlisten: UnlistenFn[] = [];
	/** The newest snapshot not sent yet. */
	#next: string | undefined;
	#writing = false;

	constructor(private ws: Target) {}

	async init() {
		const ws = this.ws;
		// The saved doc and the listeners are independent IPCs: wait for them together. Each
		// handle is kept as it resolves, so `dispose()` sees it even if the load fails.
		const track = (p: Promise<UnlistenFn>) => p.then((u) => void this.#unlisten.push(u));
		// Bumped by every reconnect: an error still waiting for its messages when that happens is stale and dropped.
		let reconnects = 0;
		const [{ doc: raw, recovered }] = await Promise.all([
			this.#read(),
			track(
				listen<{ ev: string; pty?: string; title?: string; code?: number | null }>("host://event", (e) =>
					ws.ptyEvent(e.payload),
				),
			),
			track(
				// A payload is `{code, args, message}` (or a bare string from an older shell).
				listen<unknown>("host://error", async (e) => {
					const seen = reconnects;
					const text = await hostTextLoaded(parseWire(e.payload) ?? {});
					if (seen !== reconnects) return;
					ws.hostError = text;
					// The connect loop retries every few seconds: one toast with a count, not one per retry.
					void errors.captureHost(text);
				}),
			),
			track(
				listen("host://reconnected", () => {
					reconnects++;
					ws.ptysKnown = false;
					ws.hostError = null;
					errors.hostReachable();
					void ws.syncPtys();
				}),
			),
		]);
		ws.doc = { ...emptyDoc(), ...(raw ?? {}) };
		// A tab of the old omp chat: its pipe process has no view now. It becomes an ended terminal of the same session.
		for (const t of ws.doc.tabs) {
			if (!("chat" in t)) continue;
			delete t.chat;
			if (t.pty) void host.ptyKill(t.pty).catch(() => {});
		}
		restToAsk(ws.doc);
		ws.loaded = true;
		if (recovered)
			toast.error(
				recovered.kept
					? m.shell_toasts_workspace_recovered({ path: recovered.kept })
					: recovered.newer
						? m.shell_toasts_workspace_newer({ path: recovered.path })
						: m.shell_toasts_workspace_unreadable({ reason: recovered.error ?? "", path: recovered.path }),
				NOTICE_MS,
			);
		await ws.syncPtys();
		// The file is still where it was: saving this session's empty workspace would be the data loss the notice is about.
		if (recovered && !recovered.kept) return;
		const serialize = docSerializer();
		$effect.root(() => {
			$effect(() => {
				const snapshot = serialize(ws.doc);
				clearTimeout(this.#saveTimer);
				this.#saveTimer = window.setTimeout(() => {
					void this.write(snapshot);
				}, SAVE_DEBOUNCE_MS);
			});
		});
		this.saving = true;
	}

	/** One save at a time, so they land in order (the command runs off the main thread). While one runs, only the newest
	 * snapshot waits. */
	async write(snapshot: string) {
		this.#next = snapshot;
		if (this.#writing) return;
		this.#writing = true;
		while (this.#next !== undefined) {
			const doc = JSON.parse(this.#next);
			this.#next = undefined;
			await invoke("workspace_save", { doc }).catch((e) => toast.error(errText(e)));
		}
		this.#writing = false;
	}

	/** The saved document, always: Rust repairs it, sets an unusable file aside and reports it; a command that fails
	 * still opens an empty workspace, never a rejected load, which left `ws.loaded` false and the ready gate shut. */
	async #read(): Promise<WorkspaceLoad> {
		try {
			return await invoke<WorkspaceLoad>("workspace_load");
		} catch (e) {
			return { doc: null, recovered: { path: "workspace.json", kept: null, error: errText(e) } };
		}
	}

	dispose() {
		this.#unlisten.forEach((u) => u());
		this.#unlisten = [];
	}
}
