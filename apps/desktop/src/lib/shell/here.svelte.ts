/**
 * Where the person is: ONE current place, whatever view is on screen. The strip of projects and servers, the sidebar,
 * the headers and Back all read it here, so no screen can mark one place while showing another. The crew's views name
 * theirs once their code is loaded (`crew/workspace/navigate.svelte.ts`): nothing here loads the crew at startup.
 */
import type { Page } from "#lib/shell/history.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { m } from "#lib/i18n/m.ts";

export type Place =
	/** The open project: its work, its page, its channels, a crewmate that takes part in it. */
	| { kind: "project" }
	/** One crew server: its page, its board and organization, who lives there. */
	| { kind: "server"; key: string }
	| { kind: "computers" }
	/** A view of everything: no project and no server is the current one. */
	| { kind: "everywhere" };

class Here {
	/** Set by the crew's navigation when it loads. */
	crew = $state.raw<{ place(): Place; page(): Page | null } | null>(null);

	place = $derived.by((): Place => {
		if (ws.view === "worktree" || ws.view === "project" || ws.view === "channel") return { kind: "project" };
		if (ws.view === "computers") return { kind: "computers" };
		if (ws.view === "crew" && this.crew) return this.crew.place();
		return { kind: "everywhere" };
	});

	/** The view on screen as Back finds it again; `null` for the workbench, whose visits are tabs. */
	page = $derived.by((): Page | null => {
		const view = ws.view;
		// A loose file is closed from its own strip; coming back to an empty editor would be a dead end.
		if (view === "worktree" || view === "file") return null;
		if (view === "crew") return this.crew?.page() ?? null;
		if (view === "project") {
			const p = store.current;
			if (!p) return null;
			const id = p.parent ?? p.id;
			return {
				id: `project:${id}`,
				name: () => store.projects.find((x) => x.id === id)?.name ?? "",
				alive: () => store.projects.some((x) => x.id === id),
				go: () => {
					store.selected = id;
					ws.view = "project";
				},
			};
		}
		return {
			id: view,
			name: () =>
				view === "agents"
					? m.shell_commands_agents()
					: view === "waiting"
						? m.chat_decision_region()
						: view === "computers"
							? m.place_computers_title()
							: m.channels_title(),
			alive: () => true,
			go: () => (ws.view = view),
		};
	});
}

export const here = new Here();
