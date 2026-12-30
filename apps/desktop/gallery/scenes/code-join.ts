import { scene } from "../scene.ts";

/** Typing a code that found nothing: what was recognised, and what to do. */
export default scene({
	component: () => import("#lib/crew/onboarding/JoinStep.svelte"),
	props: {
		join: {
			input: "k7qf2 m9xtp",
			node: "",
			name: "",
			busy: false,
			needsNode: false,
			failure: {
				title: "No computer shows that code",
				body: "Check the letters. A code lasts 10 minutes and works once, so ask for a new one.",
				detail: "no computer shows that code",
				retry: false,
			},
			edited: () => {},
			submit: () => {},
		},
	},
	backend: {},
});
