import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/chat/gallery/Finish.svelte"),
	props: () => ({ ...picked("finish-checks"), unfold: true }) as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
});
