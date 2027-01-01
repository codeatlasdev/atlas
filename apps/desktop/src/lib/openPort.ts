import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { openPreview } from "#lib/stores/browser.svelte.ts";
import type { Worktree } from "#lib/stores/workspace.svelte.ts";

/**
 * The address of `port` of `w` on this machine; a remote port goes through an ssh -L forward first. `ssh_forward` reuses
 * a forward whose ssh still runs and replaces a dead one, so nothing is cached here.
 */
export async function portUrl(w: Worktree, port: number): Promise<string> {
	const local = w.hostId
		? await invoke<number>("ssh_forward", { alias: w.hostId.replace(/^ssh:/, ""), port })
		: port;
	return `http://localhost:${local}`;
}

/** In the app's browser, or in the system browser (`external`). */
export async function openPort(w: Worktree, port: number, external = false) {
	try {
		await openPreview(w.id, await portUrl(w, port), external);
	} catch (e) {
		toast.error(errText(e));
	}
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
