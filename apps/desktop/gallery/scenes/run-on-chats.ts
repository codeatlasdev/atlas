import menus from "#lib/__fixtures__/chat-commands.json";
import WelcomeChats from "#lib/components/WelcomeChats.svelte";
import { agents } from "#lib/stores/agents.svelte.ts";
import { computerBackend, loadComputers, placed } from "../computers.ts";
import { hostd } from "./common.ts";
import { scene } from "../scene.ts";

/** The empty worktree's way into a chat, on another computer. */
export default scene({
	component: () => Promise.resolve({ default: WelcomeChats }),
	props: { worktreeId: "shop" },
	backend: {
		...computerBackend,
		projects_list: placed,
		settings_get: { runOn: { computer: { shop: "n-build" }, same: {} } },
		agent_list: [{ id: "claude", label: "Claude Code", installed: true, chat: true }],
		agent_bind: null,
		host_call: hostd({
			chat_sessions: { sessions: [], more: false },
			chat_open: {},
			chat_draft: {},
			chat_commands: menus.claude,
			chat_models: { engines: {} },
		}),
	},
	setup: () => Promise.all([loadComputers(), agents.refresh()]),
});
