import { scene } from "../scene.ts";
import { backend } from "./common.ts";
import DockSettings from "#lib/components/settings/DockSettings.svelte";

let prefs = {
	enabled: true,
	edge: "right",
	size: "medium",
	autoHide: false,
	listChats: true,
	listCrewmates: true,
	pinned: [],
	muted: [],
	summon: "ctrl-alt-space",
	toggle: "",
};

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: DockSettings },
	backend: {
		...backend,
		dock_prefs: () => prefs,
		dock_prefs_set: ({ prefs: next }: { prefs: typeof prefs }) => (prefs = next),
	},
});
