import capture from "#lib/__fixtures__/capture-prefs.json";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";
import CaptureSettings from "#lib/components/settings/CaptureSettings.svelte";

let prefs = capture.prefs;

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: CaptureSettings },
	backend: {
		relaunch: null,
		...backend,
		shots_prefs: () => prefs,
		shots_prefs_set: ({ prefs: next }: { prefs: typeof prefs }) => (prefs = next),
		shots_presets: capture.presets,
		shots_permission: { granted: false },
		shots_record_capabilities: { systemAudio: false, microphone: true, reason: "No system audio here." },
		shots_history: { entries: [] },
		shots_permission_request: { granted: true },
		shots_pick_folder: null,
		shots_open_settings: null,
		shots_open_shortcuts_settings: null,
		dock_prefs: { enabled: true, summon: "ctrl-alt-space", toggle: "" },
		hotkey_check: { kind: "ok" },
	},
});
