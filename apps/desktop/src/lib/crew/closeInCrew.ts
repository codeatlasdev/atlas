/** ⌘W on the Crew side, from the innermost out: a panel, the crewmate's terminal, the conversation. */
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { taskTerminal } from "#lib/crew/terminal/taskTerminal.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

export function closeInCrew() {
	if (crewNav.panel) return crewNav.closePanel();
	const open = crew.selected;
	if (crewView.value !== "chat" || !open) return;
	if (taskTerminal.of(open.hostKey, open.crewmateId)) taskTerminal.open = null;
	else crew.deselect();
}
