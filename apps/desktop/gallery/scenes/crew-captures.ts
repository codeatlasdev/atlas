import { scene } from "../scene.ts";
import { backend } from "./common.ts";

const shot = (color: string) => async () => ({
	mime: "image/svg+xml",
	bytes: new TextEncoder().encode(
		`<svg xmlns="http://www.w3.org/2000/svg" width="900" height="560"><rect width="900" height="560" fill="${color}"/></svg>`,
	),
});

/** A task's captures, full size over the app. */
export default scene({
	component: () => import("#lib/crew/chat/CaptureViewer.svelte"),
	props: {
		items: [
			{ label: "The cart on a phone", load: shot("#264653") },
			{ label: "The cart on a desk", load: shot("#2a9d8f") },
		],
		index: 0,
		onindex: () => {},
		onclose: () => {},
	},
	backend,
});
