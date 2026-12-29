import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

/** A long answer with its row: a path that opens, a list, code with a long line and a table. */
export default scene({
	component: () => import("#lib/chat/Chat.svelte"),
	props: () => picked("answer") as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
});
