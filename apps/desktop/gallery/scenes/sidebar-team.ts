import Sidebar from "#lib/components/Sidebar.svelte";
import { withTeam } from "../place.ts";
import { scene } from "../scene.ts";

/** The one sidebar with a team: the project's crewmates under it, then the person's own terminals and chats. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: Sidebar, onJump: () => {} },
	...withTeam,
});
