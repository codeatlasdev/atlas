/** What one place (a worktree) is offered after its terminals were lost and brought back. */
import { host, type PtySummary } from "#lib/host.ts";
import type { Tab } from "#lib/stores/workspace.svelte.ts";

export interface Returned {
	tab: Tab;
	pty: string;
	/** `run`: hostd types the registered command. `session`: the app restarts the agent's session. `none`: nothing. */
	how: "run" | "session" | "none";
	/** The command in full, as it will run; empty when it is Atlas's own restart of the tab's agent. */
	line: string;
}

/**
 * The terminals of open tabs that a reboot or a crash lost get their shell back before anything is drawn. Nothing
 * runs: what can continue is offered (`ReturnedLine`). An agent tab that only this app knows how to continue is left
 * for its Restart, which opens the session itself.
 */
export async function bringBack(tabs: Tab[], list: PtySummary[]): Promise<PtySummary[]> {
	const lost = list.filter(
		(p) =>
			p.returned &&
			!p.returned.restored &&
			tabs.some(
				(t) =>
					t.pty === p.pty &&
					!t.watch &&
					!(t.agent && !t.typed && t.session && p.returned?.command.kind !== "resume"),
			),
	);
	if (!lost.length) return list;
	// One that fails stays ended, with its Restart.
	for (const p of lost) await host.ptyReturn(p.pty).catch(() => {});
	return host.ptyList();
}

export function returnedIn(tabs: Tab[], ptys: Record<string, PtySummary>): Returned[] {
	return tabs.flatMap((tab): Returned[] => {
		const pty = tab.pty;
		const back = pty && !tab.watch ? ptys[pty]?.returned : undefined;
		if (!pty || !back) return [];
		if (back.command.kind === "resume") return [{ tab, pty, how: "run", line: back.command.line }];
		return [
			{
				tab,
				pty,
				how: tab.agent && !tab.typed && tab.session && !back.restored ? "session" : "none",
				line: "",
			},
		];
	});
}
