import { welcome } from "#lib/onboarding/firstRunState.svelte.ts";
import { scene } from "../scene.ts";
import { backend, hostd } from "./common.ts";

/** The last question: which agent new chats use. */
export default scene({
	component: () => import("#lib/onboarding/Welcome.svelte"),
	props: { onfinish: () => {}, onskip: () => {} },
	backend: {
		...backend,
		host_call: hostd({
			chat_models: {
				engines: {
					omp: { status: "ok", models: [] },
					claude: { status: "ok", models: [] },
					codex: { status: "signed_out" },
					opencode: { status: "missing" },
				},
			},
		}),
	},
	setup: () => void (welcome.phase = "agent"),
});
