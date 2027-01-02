/** What a row of the sidebar contributes to the closed thing it is in (`held.ts`). */
import { crewPresence } from "#lib/crew/status/crewPresence.ts";
import type { Crewmate } from "#lib/stores/crew.svelte.ts";
import type { Entry } from "#lib/sessions/rows.ts";
import { isShown, type OpenRow } from "#lib/stores/openAgents.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { markOf, type Inside, type Mark } from "./held.ts";

/** A terminal whose program ended badly; one the person ended is closed, not listed. */
const failed = (pty: string | undefined): Mark | null => (pty && ws.exited[pty] ? "failed" : null);

export const insideOf = {
	row: (a: OpenRow): Inside => ({ current: isShown(a.tab), mark: markOf(a.state) ?? failed(a.tab.pty) }),
	entry: (e: Entry): Inside =>
		"open" in e
			? insideOf.row(e.open)
			: { mark: e.closed.state === "waiting" || e.closed.state === "working" ? e.closed.state : null },
	crewmate(hostKey: string, crewmate: Crewmate, on: (hostKey: string, id: string) => boolean): Inside {
		const { kind } = crewPresence(hostKey, crewmate).presence;
		return {
			current: on(hostKey, crewmate.id),
			mark:
				kind === "needs_you"
					? "waiting"
					: kind === "failed"
						? "failed"
						: kind === "working"
							? "working"
							: null,
		};
	},
};
