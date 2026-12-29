/** The notice after closing a tab, with Undo (#1573). */
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

const rest = { loses: false, known: true, name: "omp", busy: false, helpers: 0, commands: [] };

export default scene({
	component: () => import("../CloseUndo.svelte"),
	backend: {
		...backend,
		host_call: ({ cmd }: { cmd: string }) => (cmd === "pty_running" ? rest : {}),
	},
});
