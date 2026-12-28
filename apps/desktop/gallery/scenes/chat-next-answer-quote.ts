import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/chat/Chat.svelte"),
	props: () => picked("answer") as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
	// What the app.s `nativeFeel()` sets: without it an answer cannot be selected, and WebKit paints no highlight on it.
	setup: () => void (document.documentElement.dataset.caNative = ""),
	open: () =>
		void setTimeout(() => {
			const words = document.querySelector(".md-result p");
			if (!words) return;
			getSelection()?.selectAllChildren(words);
			// A page nobody touched does not always say it by itself.
			document.dispatchEvent(new Event("selectionchange"));
		}, 100),
});
