import { invoke } from "@tauri-apps/api/core";
import { toast } from "@codeatlasdev/ui";
import { api, errText } from "#lib/api.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
export { toUrl } from "#lib/url.ts";

const HISTORY_MAX = 50;

export function rememberUrl(worktreeId: string, url: string) {
	const h = ws.doc.urlHistory[worktreeId] ?? [];
	ws.doc.urlHistory[worktreeId] = [url, ...h.filter((u) => u !== url)].slice(0, HISTORY_MAX);
}

class BrowserPrefs {
	/** Where services/ports/links open: `atlas` (embedded) or `system`. */
	openIn = $state<"atlas" | "system">("atlas");

	async init() {
		const s = await api.settings();
		if (s.openServicesIn === "system") this.openIn = "system";
	}

	async set(v: "atlas" | "system") {
		this.openIn = v;
		await api.settingsPatch({ openServicesIn: v }).catch((e) => toast.error(errText(e)));
	}
}

export const browserPrefs = new BrowserPrefs();

/** The keys a focused browser tab takes from the app's commands, as every browser has them. */
export const BROWSER_STROKES = ["cmd-l", "cmd-r"] as const;

/** The open browser tabs, so a key can reach the focused one (registered by BrowserTab.svelte). */
export const browserPanes = new Map<string, { focusAddress: () => void; reload: () => void }>();

/** The action of `stroke` in the focused tab when that is a browser. */
export function browserKey(stroke: string): (() => void) | undefined {
	if (stroke !== "cmd-l" && stroke !== "cmd-r") return;
	const w = ws.appMode === "ide" && ws.view === "worktree" ? ws.selected : undefined;
	const tab = w && ws.focusedTab(w.id);
	// Claimed by the tab's kind, not by the pane: the menu asks before the component has mounted.
	if (tab?.kind !== "browser") return;
	return () => {
		const pane = browserPanes.get(tab.id);
		if (stroke === "cmd-l") pane?.focusAddress();
		else pane?.reload();
	};
}

/** Open a URL for a worktree (service, port, link): embedded tab or system browser. */
export async function openPreview(worktreeId: string, url: string, external = false) {
	if (external || browserPrefs.openIn === "system" || !/^https?:/i.test(url)) {
		await api.openUrl(url);
		return;
	}
	const existing = ws.tabsOf(worktreeId).find((t) => t.kind === "browser" && t.url === url);
	if (existing) ws.activate(existing.id);
	else ws.openTab(worktreeId, { kind: "browser", label: new URL(url).host, url });
	rememberUrl(worktreeId, url);
}
