import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/onboarding/deck/Deck.svelte"),
	props: { onfinish: () => {}, onskip: () => {} },
	backend: { ...backend },
});
