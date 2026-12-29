/** A crew chat with a card docked: what the three `crew-decision-*` scenes are made of. */
import CrewmateView from "../src/routes/(app)/CrewmateView.svelte";
import { bootCrew, crewBackend, mate, NOW, task } from "./crew.ts";

export const PUSH = {
	req: "req-1",
	tool_name: "Bash",
	tool_input: { command: "git push -f origin feat/cart" },
	pane_key: "crew:c1:t1",
	action_hash: "0f1e2d3c4b5a69780f1e2d3c4b5a6978",
	rule: {
		id: "default.destructive",
		label: "Destructive commands wait for a person",
		reason: "this command destroys data",
	},
};

export function crewScene({
	over = {},
	running = {},
	more = {},
	setup,
}: {
	over?: Record<string, unknown>;
	running?: Record<string, unknown>;
	more?: Record<string, unknown>;
	setup?: () => unknown;
}) {
	return {
		component: () => import("./InApp.svelte"),
		props: { part: CrewmateView },
		backend: {
			...crewBackend(
				[mate(0, { state: "needs_you", running_task: { id: "t1" }, ...over })],
				[task({ state: "running", started_at: NOW - 90, ...running })],
			),
			...more,
		},
		setup: async () => {
			// The chat's code is loaded on demand: without it the pictures and rules would see the skeleton.
			await import("#lib/crew/chat/CrewChat.svelte");
			await bootCrew("c1");
			await setup?.();
		},
	};
}
