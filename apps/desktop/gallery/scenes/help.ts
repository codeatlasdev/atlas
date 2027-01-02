import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

/** Help, opened on "Computers and servers" with a server left half added. */
export default scene({
	component: () => import("#lib/onboarding/Help.svelte"),
	backend,
	setup: () => {
		ws.view = "computers";
		crewOnboarding.keep({ address: "ubuntu@build.example.com" });
	},
});
