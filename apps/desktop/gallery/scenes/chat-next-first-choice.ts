import FirstChoice from "#lib/projectChat/FirstChoice.svelte";
import { m } from "#lib/i18n/m.ts";
import { choiceDialog } from "#lib/stores/ask.svelte.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

const ask = () =>
	void choiceDialog(m.project_chat_first_title({ agent: "Claude Code" }), {
		description: m.project_chat_first_description(),
		confirmLabel: m.project_chat_first_chat(),
		cancelLabel: m.project_chat_first_terminal(),
		art: FirstChoice,
	});

export default scene({
	component: () => import("../Nothing.svelte"),
	backend,
	open: ask,
});
