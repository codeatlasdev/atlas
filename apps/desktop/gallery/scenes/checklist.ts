import { onboarding } from "#lib/onboarding/state.svelte.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects, registerCommands } from "./common.ts";

export default scene({
	component: () => import("#lib/onboarding/Checklist.svelte"),
	backend: { ...backend, settings_get: { onboarding: { firstRunDone: true } } },
	setup: async () => {
		await Promise.all([loadProjects(), registerCommands()]);
		await onboarding.init();
	},
	// The items are what is on trial, and the card starts folded.
	open: () =>
		queueMicrotask(() => document.querySelector<HTMLButtonElement>('button[aria-expanded="false"]')?.click()),
});
