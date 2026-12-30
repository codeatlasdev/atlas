import { scene } from "../scene.ts";

/** "Add a device, Computer" after too many wrong tries ended the code. */
export default scene({
	component: () => import("#lib/crew/settings/ComputerPair.svelte"),
	props: { pairing: null, now: 0, busy: false, error: null, ended: true, onstart: () => {} },
	backend: {},
});
