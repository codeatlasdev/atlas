import { crewScene } from "../crew-decision.ts";
import { scene } from "../scene.ts";

/** A crewmate's open question, docked above the box. */
export default scene(
	crewScene({
		running: {
			ask: {
				id: "a1",
				question: "Which database should the cart use?",
				options: [
					{ key: "A", title: "Postgres", subtitle: "What the rest of the shop runs on" },
					{ key: "B", title: "MariaDB", subtitle: "What the old cart still has" },
				],
			},
		},
	}),
);
