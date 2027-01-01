import { scene } from "../scene.ts";
import { backend, hostd } from "./common.ts";

/** The first screen of the app: find the projects, or point at a folder. */
export default scene({
	component: () => import("#lib/onboarding/Welcome.svelte"),
	props: { onfinish: () => {}, onskip: () => {} },
	backend: { ...backend, host_call: hostd({ chat_models: { engines: {} } }) },
});
