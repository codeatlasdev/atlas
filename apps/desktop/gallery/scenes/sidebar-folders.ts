import Sidebar from "#lib/components/Sidebar.svelte";
import { withFolders } from "../folders.ts";
import { scene } from "../scene.ts";

/** Folders under the project: open, closed with its count, and empty. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: Sidebar, onJump: () => {} },
	...withFolders,
});
