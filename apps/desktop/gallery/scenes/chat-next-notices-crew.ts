import CrewmateView from "../../src/routes/(app)/CrewmateView.svelte";
import { scene } from "../scene.ts";
import InApp from "../InApp.svelte";
import { bootCrew, crewBackend, mate, NOW, task } from "../crew.ts";

/** The crew chat with a card of the corner over it. */
export default scene({
	component: () => import("../ChatNotices.svelte"),
	props: { part: InApp, partProps: { part: CrewmateView } },
	backend: crewBackend(
		[mate(0, { state: "working", running_task: { id: "t1" } })],
		[
			task({
				state: "running",
				ts: NOW - 95,
				started_at: NOW - 90,
				steps: [
					{ ts: NOW - 70, text: "Grep total in src" },
					{ ts: NOW - 40, text: "Read src/cart.ts" },
				],
			}),
		],
	),
	setup: () => bootCrew("c1"),
});
