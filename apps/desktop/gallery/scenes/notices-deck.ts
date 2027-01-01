import { scene } from "../scene.ts";

/** Three notices at once: one whole, the others behind it. */
export default scene({
	component: () => import("../Notices.svelte"),
	props: { show: "deck" },
	backend: {},
});
