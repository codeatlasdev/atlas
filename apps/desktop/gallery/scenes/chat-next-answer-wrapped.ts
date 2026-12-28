import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/chat/Chat.svelte"),
	props: () => picked("answer") as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
	// Only where it is off: the runner opens again after it comes back.
	open: () =>
		requestAnimationFrame(() =>
			document.querySelector<HTMLElement>('.code-wrap[aria-pressed="false"]')?.click(),
		),
});
