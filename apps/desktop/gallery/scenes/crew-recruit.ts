import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

/** The first question of recruiting a crewmate. */
export default scene({
	component: () => import("#lib/crew/recruit/RecruitPanel.svelte"),
	props: { seed: { hostKey: HOST }, onclose: () => {} },
	backend: crewBackend(crewOf(1)),
	setup: () => bootCrew(),
});
