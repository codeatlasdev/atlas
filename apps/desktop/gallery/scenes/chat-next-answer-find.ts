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
		requestAnimationFrame(() => {
			document
				.querySelector("[data-chat] textarea")
				?.dispatchEvent(
					new KeyboardEvent("keydown", {
						key: "f",
						code: "KeyF",
						metaKey: true,
						ctrlKey: false,
						bubbles: true,
					}),
				);
			requestAnimationFrame(() => {
				const input = document.querySelector<HTMLInputElement>("[role=search] input");
				// Words already there are the person's: find keeps them.
				if (!input || input.value) return;
				input.value = "coupon";
				input.dispatchEvent(new Event("input", { bubbles: true }));
			});
		}),
});
