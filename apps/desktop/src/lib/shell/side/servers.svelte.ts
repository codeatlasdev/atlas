/**
 * The crew servers as the project strip shows them, each a tile after the projects. Loaded after the app opened: the
 * crew store stays out of the start.
 */
import { crewServerLabel } from "#lib/crew/sshTarget.ts";
import { readRole } from "#lib/crew/people/people.svelte.ts";
import { mayPause } from "#lib/crew/workspace/actions.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import type { PointerMenuItem } from "#lib/components/PointerMenu.svelte";
import { errText } from "#lib/api.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { m } from "#lib/i18n/m.ts";
import { doingWords, type Doing } from "#lib/shell/doing.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { toast } from "@codeatlasdev/ui";

export interface ServerTile {
	key: string;
	name: string;
	/** It does not answer: nothing about what happens there is known. */
	away: boolean;
	paused: boolean;
	doing: Doing;
	/** Its state in words, for the line above the strip and a screen reader. */
	words: string[];
}

/** The crew has said which servers there are: until then the strip keeps the ones of last time. */
export const serversKnown = (): boolean => crew.servers.some((h) => h.key !== "") || crew.settled;

export function serverTiles(): ServerTile[] {
	const remote = crew.servers.filter((h) => h.key !== "");
	return dedupeBy(remote, (h) => h.key).map((h) => {
		const conn = crew.connOf(h);
		const mates = conn === "ok" ? crewWaiting.mates.filter((c) => c.hostKey === h.key) : [];
		const paused = !!h.paused;
		const doing: Doing = {
			waiting: mates.filter((c) => c.rank === 0).length,
			// Paused: nothing runs.
			working: paused ? 0 : mates.filter((c) => c.rank === 1).length,
			unread: false,
			services: "off",
		};
		const state =
			conn === "ok"
				? m.crew_workspace_sidebar_footer_server_online()
				: conn === "updating"
					? m.crew_workspace_sidebar_footer_server_updating()
					: conn === "unreachable"
						? m.crew_workspace_sidebar_footer_server_unreachable()
						: m.crew_workspace_sidebar_footer_server_connecting();
		return {
			key: h.key,
			name: crewServerLabel(h.name),
			away: conn === "unreachable",
			paused,
			doing,
			words: [
				...(paused && conn === "ok" ? [m.crew_workspace_sidebar_footer_paused()] : [state]),
				...doingWords(doing),
			],
		};
	});
}

/** The server whose page is on screen. */
export const openServerKey = (): string | null =>
	ws.view === "crew" && crewNav.panel?.kind === "settings" ? crewNav.panel.hostKey : null;

export const openServer = (hostKey: string, section?: string) => crewNav.openSettings({ hostKey, section });

export async function serverMenu(key: string): Promise<PointerMenuItem[]> {
	// The role decides whether Pause is offered, and nothing else may have read it yet (#1364).
	if (crew.servers.some((s) => s.key === key && crew.connOf(s) === "ok")) await readRole(key);
	const h = crew.servers.find((s) => s.key === key);
	if (!h) return [];
	const pause = () =>
		void (h.paused ? crew.resumeServer(key) : crew.pauseServer(key)).catch((e) => toast.error(errText(e)));
	return [
		{ label: m.common_action_open(), run: () => openServer(key) },
		// Only where this person may, and the server answers: else the press would only be refused.
		...(crew.connOf(h) === "ok" && mayPause(h)
			? [{ label: h.paused ? m.crew_status_action_resume() : m.crew_status_action_pause(), run: pause }]
			: []),
		{
			label: m.crew_workspace_integrations_catalog_integrations(),
			group: 1,
			run: () => openServer(key, "integrations"),
		},
		{ label: m.place_people(), group: 1, run: () => openServer(key, "people") },
	];
}
