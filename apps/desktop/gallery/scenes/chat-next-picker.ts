import { engines, selection } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

/** The engine and model picker, open: on its own, as nothing of the thread is under test here. */
export default scene({
	component: () => import("#lib/chat/ModelPicker.svelte"),
	props: {
		engines,
		selection,
		onselect: () => {},
		onrefresh: () => {},
		onfix: () => {},
	},
	backend,
	frame: "frame-chat",
	open: () => document.querySelector<HTMLButtonElement>(".chat-pill")?.click(),
});
