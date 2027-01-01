import Sidebar from "#lib/components/Sidebar.svelte";
import { withFolders } from "../folders.ts";
import { scene } from "../scene.ts";

/** The menu of one folder. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: Sidebar, onJump: () => {} },
	...withFolders,
	open: () => {
		const press = () => {
			const more = document.querySelector<HTMLButtonElement>('button[aria-label$="Release"]');
			if (more) more.click();
			else setTimeout(press, 50);
		};
		press();
	},
});
