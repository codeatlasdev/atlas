import CrewmateView from "../../src/routes/(app)/CrewmateView.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, mate, NOW, task } from "../crew.ts";

/** A call held for the person. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: CrewmateView },
	backend: crewBackend(
		[
			mate(0, {
				state: "needs_you",
				running_task: { id: "t1" },
				pending_approval: {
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
				},
			}),
		],
		[task({ state: "running", started_at: NOW - 90 })],
	),
	setup: () => bootCrew("c1"),
});
