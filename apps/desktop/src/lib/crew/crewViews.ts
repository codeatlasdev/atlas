/**
 * Owns: the views of the crew in the main column and the one way to show one: whatever was on screen (a project's page,
 * the workbench, a profile or the recruit flow over the view), choosing a view shows that view.
 * Kept free of components and messages.
 */
import { crewView, type CrewView } from "#lib/crew/crewView.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { crewNav, type Scope } from "#lib/crew/workspace/navigate.svelte.ts";
import { here } from "#lib/shell/here.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";

/** What a view of the crew opened now is about: the place the person is in, so they stay in it. */
function scopeHere(): Scope {
	const at = here.place;
	if (at.kind === "server") return at;
	const p = store.current;
	if (ws.view === "project" && p) return { kind: "project", id: p.parent ?? p.id };
	return ws.view === "crew" ? crewNav.scope : null;
}

/** Show `view`, closing the panel (profile, recruit) that covers whichever view was up. */
export function showView(view: CrewView): void {
	crewNav.scope = scopeHere();
	crewNav.dropPanel();
	crewView.value = view;
	// The crewmate that was open last comes back at once, before a caller that would pick the first one.
	if (view === "chat" && !crew.selected) void crew.restoreSelection();
	ws.view = "crew";
}
