import CrewmateView from "../../src/routes/(app)/CrewmateView.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, mate, NOW, task } from "../crew.ts";

/** A question the crewmate waits on. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: CrewmateView },
	backend: crewBackend(
		[mate(0, { state: "needs_you", running_task: { id: "t1" } })],
		[
			task({
				state: "running",
				started_at: NOW - 90,
				ask: {
					question: "Which database should the shop use?",
					options: [
						{ key: "pg", title: "PostgreSQL" },
						{ key: "sqlite", title: "SQLite" },
					],
				},
			}),
		],
	),
	setup: () => bootCrew("c1"),
});
