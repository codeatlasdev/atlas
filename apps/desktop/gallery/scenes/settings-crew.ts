import CrewSettings from "#lib/components/CrewSettings.svelte";
import { bootCrew, crewBackend } from "../crew.ts";
import { scene } from "../scene.ts";

/** Settings > Atlas Crew: what belongs to this computer, with What's new and the tour. */
export default scene({
	component: () => import("../InSettings.svelte"),
	props: { page: CrewSettings },
	backend: crewBackend([], []),
	setup: async () => {
		const { updates } = await import("#lib/stores/updates.svelte.ts");
		updates.open = true;
		await bootCrew();
	},
});
