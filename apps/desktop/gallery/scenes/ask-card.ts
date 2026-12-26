import "#lib/crew/chat/chat.css";
import { invoke } from "@tauri-apps/api/core";
import { normalizeTask } from "#lib/crew/wire.ts";
import { scene } from "../scene.ts";
import { backend } from "./common.ts";

/** A question as an agent writes it: nothing stops it repeating an option. */
const task = {
	id: "t1",
	title: "Choose a database",
	state: "needs_you",
	ts: 1_760_000_000,
	ask: {
		question: "Which database should the shop use?",
		options: [
			{ key: "pg", title: "PostgreSQL" },
			{ key: "sqlite", title: "SQLite" },
		],
	},
};

export default scene({
	component: () => import("#lib/crew/chat/AskCard.svelte"),
	// Through the app's own reading of a task: what it removes is removed.
	props: (derive) => ({
		ask: normalizeTask(derive.data(task) as never).ask,
		onanswer: (text: string) => void invoke("gallery:answer", { text }),
		onpick: (key: string) => void invoke("gallery:pick", { key }),
	}),
	backend,
	frame: "frame-chat",
	inside: ["chat-col", "thread", "msg-in", "msg-in-body"],
});
