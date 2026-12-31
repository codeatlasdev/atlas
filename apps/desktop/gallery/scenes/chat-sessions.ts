import { scene } from "../scene.ts";
import { chatSessions } from "../sessions.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** The list of every engine's sessions, open: at work in a terminal, waiting, ended, of a deleted folder. */
export default scene({
	component: () => import("#lib/projectChat/SessionPicker.svelte"),
	props: { from: { worktreeId: "shop" }, self: "c2" },
	backend: {
		...backend,
		host_call: hostd({
			chat_sessions: chatSessions,
			chat_open: { conversation: "c9" },
			exec: { code: 1, stdout: "", stderr: "" },
		}),
	},
	setup: loadProjects,
	open: () => {
		const press = () => {
			const button = document.querySelector<HTMLElement>("button[aria-haspopup]");
			if (button) button.click();
			else requestAnimationFrame(press);
		};
		requestAnimationFrame(press);
	},
});
