import ProjectPage from "#lib/place/ProjectPage.svelte";
import { scene } from "../scene.ts";
import { sight, withSight } from "../talk.ts";

const { backend, setup } = withSight(sight.seen);

/** The crew's server does not answer: its crewmates say the computer is off, and nothing is said to have ended. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: ProjectPage },
	backend,
	setup: async () => {
		await setup();
		const { crew } = await import("#lib/stores/crew.svelte.ts");
		crew.servers = crew.servers.map((h) => (h.key ? { ...h, ok: false, conn: "unreachable" } : h));
	},
});
