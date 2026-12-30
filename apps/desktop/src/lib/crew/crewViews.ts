/**
 * Owns: the views of the crew in the main column and the one way to show one: whatever was on screen (a project's page,
 * the workbench, a profile or the recruit flow over the view), choosing a view shows that view.
 * Kept free of components and messages.
 */
import { crewView, type CrewView } from "#lib/crew/crewView.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";

/** Show `view`, closing the panel (profile, recruit) that covers whichever view was up. */
export function showView(view: CrewView): void {
	crewNav.dropPanel();
	crewView.value = view;
	// The crewmate that was open last comes back at once, before a caller that would pick the first one.
	if (view === "chat" && !crew.selected) void crew.restoreSelection();
	ws.view = "crew";
}
