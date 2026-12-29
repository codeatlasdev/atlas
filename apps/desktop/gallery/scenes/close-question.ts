/** Closing a tab whose agent still has helpers and commands (#1573). */
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("../CloseAsk.svelte"),
	props: {
		losses: [
			{ name: "omp", known: true, helpers: 6, commandCount: 1, commands: ["bun test ./closeGuard.test.ts"] },
		],
	},
	backend,
});
