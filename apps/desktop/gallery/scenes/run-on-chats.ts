import menus from "#lib/__fixtures__/chat-commands.json";
import NewChat from "#lib/projectChat/NewChat.svelte";
import { agents } from "#lib/stores/agents.svelte.ts";
import { computerBackend, loadComputers, placed } from "../computers.ts";
import { hostd } from "./common.ts";
import { scene } from "../scene.ts";

/** A worktree with nothing open: the first screen of a chat, which will run on another computer. */
export default scene({
	component: () => Promise.resolve({ default: NewChat }),
	props: { worktreeId: "shop", agent: "claude" },
	backend: {
		...computerBackend,
		projects_list: placed,
		settings_get: { runOn: { computer: { shop: "n-build" }, same: {} } },
		agent_list: [{ id: "claude", label: "Claude Code", installed: true, chat: true }],
		agent_bind: null,
		git_files: [],
		host_call: hostd({
			chat_sessions: { sessions: [], more: false },
			chat_open: {},
			chat_draft: {},
			chat_commands: menus.claude,
			chat_models: { engines: { claude: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
		}),
	},
	setup: () => Promise.all([loadComputers(), agents.refresh()]),
});
