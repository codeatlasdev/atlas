import { picked } from "#lib/chat/gallery/states.ts";
import type { AgentMail } from "#lib/mail/types.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

const line = (over: Partial<AgentMail>): AgentMail => ({
	id: "x",
	from: "wt/omp",
	to: "several_ocrs/omp-3",
	from_tab: "here",
	kind: "say",
	text: "Wait for the disk: my build needs 12 GB of it.",
	at: Date.now() - 100_000,
	state: "delivered",
	...over,
});

export default scene({
	component: () => import("../AgentTalk.svelte"),
	props: () => ({
		...(picked("agents") as unknown as Record<string, unknown>),
		lines: [
			line({ id: "sent", kind: "ask" }),
			line({ id: "refused", state: "refused", why: "away", text: "Are you still there?" }),
		],
	}),
	backend,
	frame: "frame-chat",
});
