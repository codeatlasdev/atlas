import { crewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import Help from "#lib/onboarding/Help.svelte";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

/** Help, opened on "Computers and servers" with a server left half added. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: Help },
	backend: {
		...backend,
		releases_between: [],
		host_status: { state: "ok" },
		host_diagnostics: {},
		host_pty_list: [],
	},
	setup: () => {
		ws.view = "computers";
		crewOnboarding.keep({ address: "ubuntu@build.example.com" });
	},
});
