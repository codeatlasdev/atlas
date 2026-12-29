import { crewScene, PUSH } from "../crew-decision.ts";
import { NOW } from "../crew.ts";
import { scene } from "../scene.ts";

/** The held call another person answered from Telegram: the card left, the thread says who. */
export default scene(
	crewScene({
		over: { pending_approval: PUSH },
		setup: async () => {
			const { crew } = await import("#lib/stores/crew.svelte.ts");
			crew.settledBy = {
				"req-1": { allow: true, scope: "once", at: (NOW - 30) * 1000, by: "Bia", device: "telegram" },
			};
		},
	}),
);
