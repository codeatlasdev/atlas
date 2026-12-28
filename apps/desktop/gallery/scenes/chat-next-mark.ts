import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/chat/Chat.svelte"),
	props: () => picked("pictures-done") as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
	// The viewer open on the first picture, then M: a region is being marked.
	open: () => {
		const press = () => {
			const mark = document.querySelector<HTMLElement>(".viewer header button[aria-pressed]:has(kbd)");
			if (mark) return mark.click();
			document.querySelector<HTMLElement>(".viewer") ??
				document.querySelector<HTMLElement>(".strip .picture")?.click();
			requestAnimationFrame(press);
		};
		press();
	},
});
