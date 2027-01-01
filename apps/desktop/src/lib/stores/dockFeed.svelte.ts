/**
 * Main window → agent dock. The dock (`/dock`, a separate webview) owns no workspace: this module builds a
 * `DockSnapshot` of the chats, agent terminals and crewmates from the live stores and hands it to Rust
 * (`dock_publish`). What the dock asks of this window comes back as the tray's `tray://action` (`trayFeed`).
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SvelteMap } from "svelte/reactivity";
import { buildSnapshot, type ChatRow, type DockPrefs, type DockSnapshot, type DockTheme } from "#lib/dock.ts";
import { hostCall } from "#lib/host.ts";
import { hostEvents } from "#lib/hostEventsApp.ts";
import { cssVars } from "#lib/theme.ts";
import { trayIconOf } from "#lib/shell/identity.ts";
import { shell } from "#lib/shell/shell.svelte.ts";
import { hueOf } from "#lib/shell/space.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import type { crew as Crew } from "#lib/stores/crew.svelte.ts";
import { identities } from "#lib/stores/identity.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { themes } from "#lib/stores/theme.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";

/** Agent status changes are rare; this only folds a burst (a worktree switch, a chat writing) into one publish. */
const PUBLISH_MS = 120;
const OVERVIEW_MS = 300;

/** What hostd says of each chat, including those this window never opened. */
const chats = new SvelteMap<string, ChatRow>();
/** Loaded when the dock shows: the crew store is not part of what the app needs to start. */
let crew = $state.raw<typeof Crew>();

function theme(): DockTheme | undefined {
	const t = themes.current;
	return (
		t && {
			name: t.name,
			dark: t.appearance === "dark",
			scheme: themes.selection.mode,
			vars: cssVars(t.style),
		}
	);
}

function snapshot(): DockSnapshot {
	const unseen = new Set(agents.inbox.filter((e) => !e.read).map((e) => e.tabId));
	return buildSnapshot({
		now: Date.now(),
		tabs: ws.doc.tabs,
		worktree: (id) => {
			const w = ws.worktree(id);
			return (
				w && {
					name: w.name,
					path: w.path,
					project: store.projects.find((p) => p.id === w.repoId)?.name ?? "",
				}
			);
		},
		status: (id) => agents.status[id],
		unseen: (id) => unseen.has(id),
		chats,
		crew: (crew?.servers ?? []).flatMap((h) =>
			h.crewmates.map((crewmate) => ({
				hostKey: h.key,
				hostName: h.name,
				unseen: crew!.hasUnread(h.key, crewmate.id),
				crewmate,
			})),
		),
		// A chat runs on this computer only.
		projects: store.projects.flatMap((p) => {
			const w = !p.parent && !p.missing ? ws.worktree(p.id) : undefined;
			if (!w || w.hostId) return [];
			const icon = trayIconOf(identities.iconOf(p.id), p.name, identities.dataUrlOf(p.id));
			return [{ id: w.id, name: p.name, path: w.path, icon, hue: shell.hues[p.id] ?? hueOf(p.id) }];
		}),
		engine: agents.first(true)?.id ?? null,
	});
}

let rev: string | undefined;
async function readOverview() {
	// An older hostd has no chats in it, and a silent one is said elsewhere: the dock keeps what it had.
	const r = await hostCall<{
		rev: string;
		unchanged?: boolean;
		agents?: (ChatRow & { kind?: string })[];
	}>("agents_overview", { chats: true, ...(rev ? { rev } : {}) }).catch(() => null);
	if (!r || r.unchanged) return;
	rev = r.rev;
	chats.clear();
	for (const row of r.agents ?? []) if (row.conversation) chats.set(row.conversation, row);
}

/** Start publishing; returns cleanup. Nothing is computed while the dock is hidden. */
export function startDockFeed(): () => void {
	let on = $state(false);
	let gone = false;
	let reading: number | undefined;
	const offs: Array<() => void> = [];
	const keep = (p: Promise<() => void>) => void p.then((f) => (gone ? f() : offs.push(f)));
	const read = () => {
		if (!on) return;
		window.clearTimeout(reading);
		reading = window.setTimeout(() => void readOverview(), OVERVIEW_MS);
	};
	const shown = (p: DockPrefs | undefined) => {
		on = !!p?.enabled;
		if (on && !crew) void import("#lib/stores/crew.svelte.ts").then((x) => (crew = x.crew));
		read();
	};
	keep(listen<DockPrefs>("dock://prefs", (e) => shown(e.payload)));
	keep(listen<{ ev?: string }>("host://event", (e) => e.payload.ev === "agent_session" && read()));
	offs.push(hostEvents.onReconnected(read));
	void invoke<DockPrefs>("dock_prefs").then(shown, () => {});
	const stop = $effect.root(() => {
		let timer: number | undefined;
		$effect(() => {
			if (!on) return;
			const snap = { ...snapshot(), theme: theme() };
			window.clearTimeout(timer);
			timer = window.setTimeout(
				() => void invoke("dock_publish", { snapshot: snap }).catch(() => {}),
				PUBLISH_MS,
			);
			return () => window.clearTimeout(timer);
		});
	});
	return () => {
		gone = true;
		window.clearTimeout(reading);
		offs.forEach((f) => f());
		stop();
	};
}
