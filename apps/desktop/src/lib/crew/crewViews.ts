/**
 * Owns: the four views of the crew workspace and the one way to show one. Every switcher (the segmented control in the
 * view headers and the sidebar, the hover bar, the palette and the commands) goes through `showView`, so choosing a view
 * always shows that view: a profile or the recruit flow open over it is closed, even when it is already the active one.
 * Kept free of components and messages: the startup bundle imports it.
 */
import { crewView, type CrewView } from "#lib/crew/crewView.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";

export const CREW_VIEWS: readonly CrewView[] = ["chat", "board", "attention", "organization"];

/** Show `view`, closing the panel (profile, recruit) that covers whichever view was up. */
export function showView(view: CrewView): void {
	crewNav.closePanel();
	crewView.value = view;
}
