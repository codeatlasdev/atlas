import { picked } from "#lib/chat/gallery/states.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("../ChatNotices.svelte"),
	props: () => picked("needs-long") as unknown as Record<string, unknown>,
	backend,
	frame: "frame-chat",
});
