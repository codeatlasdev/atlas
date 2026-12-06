import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { openPreview } from "#lib/stores/browser.svelte.ts";
import type { Worktree } from "#lib/stores/workspace.svelte.ts";

/**
 * In the app's browser, or in the system browser (`external`); remote ports go through an ssh -L forward first.
 * `ssh_forward` reuses a forward whose ssh still runs and replaces a dead one, so nothing is cached here.
 */
export async function openPort(w: Worktree, port: number, external = false) {
	let local = port;
	if (w.hostId) {
		try {
			local = await invoke<number>("ssh_forward", { alias: w.hostId.replace(/^ssh:/, ""), port });
		} catch (e) {
			toast.error(errText(e));
			return;
		}
	}
	void openPreview(w.id, `http://localhost:${local}`, external);
}

/**
 * Open a service of `w`. On this machine its named `url` (`http://web.shop.localhost:7980`) is the address; on an SSH
 * host that name resolves to the viewer's own machine, so the port goes through the forward as before.
 */
export async function openServiceAddress(
	w: Worktree,
	s: { url?: string | null; port?: number | null },
	external = false,
) {
	if (!w.hostId && s.url) await openPreview(w.id, s.url, external);
	else if (s.port) await openPort(w, s.port, external);
}
