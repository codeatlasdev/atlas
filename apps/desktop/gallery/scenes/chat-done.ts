import CrewmateView from "../../src/routes/(app)/CrewmateView.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, mate, NOW, task } from "../crew.ts";

/** A finished task with a reply. */
export default scene({
	component: () => import("../InApp.svelte"),
	props: { part: CrewmateView },
	backend: crewBackend(
		[mate(0)],
		[
			task({
				started_at: NOW - 290,
				finished_at: NOW - 100,
				result:
					"It can merge.\n\n- The totals are tested.\n- `cart.ts` handles an empty cart.\n\n```ts\nconst total = items.reduce((sum, i) => sum + i.price, 0);\n```",
			}),
		],
	),
	setup: () => bootCrew("c1"),
});
