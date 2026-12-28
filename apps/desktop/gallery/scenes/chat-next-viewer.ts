import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/chat/Chat.svelte"),
	props: () => picked("pictures-done") as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
	// The row may not be drawn yet on the first frame.
	open: () => {
		const press = () => {
			const picture = document.querySelector<HTMLElement>(".strip .picture");
			if (picture) picture.click();
			else requestAnimationFrame(press);
		};
		press();
	},
});
