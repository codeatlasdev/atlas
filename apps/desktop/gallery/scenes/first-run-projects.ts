import { discovery } from "#lib/stores/discovery.svelte.ts";
import { welcome } from "#lib/onboarding/firstRunState.svelte.ts";
import { scene } from "../scene.ts";
import { backend, hostd } from "./common.ts";

const found = (name: string, days: number, services = 0) => ({
	path: `/Users/ana/Projects/${name}`,
	root: "/Users/ana/Projects",
	name,
	services,
	error: null,
	branch: "main",
	remote: null,
	modified: Math.floor(Date.now() / 1000) - days * 86_400,
	has_config: services > 0,
	nested: false,
	stack: "node",
});

/** What the scan found, each ticked. */
export default scene({
	component: () => import("#lib/onboarding/Welcome.svelte"),
	props: { onfinish: () => {}, onskip: () => {} },
	backend: {
		...backend,
		projects_add: { id: "shop", root: "/Users/ana/Projects/shop", name: "shop" },
		host_call: hostd({ chat_models: { engines: {} } }),
	},
	setup: () => {
		discovery.found = [
			found("shop", 0, 4),
			found("billing", 1, 2),
			found("landing", 3),
			found("design-tokens", 9),
			found("notes", 40),
		];
		welcome.phase = "results";
	},
});
