import { detach } from "#lib/stores/closedTabs.svelte.ts";
import Sidebar from "#lib/components/Sidebar.svelte";
import views from "#lib/__fixtures__/project-views.json";
import { withFolders } from "../folders.ts";
import { scene } from "../scene.ts";

const cwd = views.detected.root;
const answer = withFolders.backend.host_call;
const chatList = [
	{ conversation: "c-old", agent: "omp", cwd, title: "Checkout rounding", state: "idle" },
	{ conversation: "c-pin", agent: "claude", cwd, title: "Weekly plan" },
	{ conversation: "c-bg", agent: "codex", cwd, title: "Migrate the tests", state: "working" },
];

// What the app remembers of last time: the kept rows have their place before hostd answers.
const remembered = JSON.parse(localStorage.getItem("atlas.folders.seen")!) as Record<
	string,
	{ id: string; items: string[] }[]
>;
remembered[cwd]!.find((f) => f.id === "f1")!.items.push("chat:c-old");
localStorage.setItem("atlas.folders.seen", JSON.stringify(remembered));
localStorage.setItem("atlas.pins.seen", JSON.stringify({ [cwd]: ["chat:c-pin"] }));
localStorage.setItem("atlas.chats.seen", JSON.stringify(chatList.map(({ state: _, ...c }) => c)));
localStorage.setItem("atlas.place.peopleRoom.folders:shop", "226");

/** What stays after a tab closes: a pinned chat, a closed one in its folder, the folder that holds the one on screen. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: Sidebar, onJump: () => {} },
	backend: {
		...withFolders.backend,
		host_call: async (call: { cmd: string; args?: { host?: string } }) => {
			if (call.cmd === "chat_list") return { chats: chatList };
			if (call.cmd === "project_folder_list") {
				const reply = (await answer(call)) as { folders: { id: string; items: string[] }[] };
				return {
					pins: ["chat:c-pin"],
					folders: reply.folders.map((f) =>
						f.id === "f1" ? { ...f, items: [...f.items, "chat:c-old"] } : f,
					),
				};
			}
			return answer(call);
		},
	},
	setup: async () => {
		await withFolders.setup();
		const { ws } = await import("#lib/stores/workspace.svelte.ts");
		// A terminal kept running, and the chat on screen inside the closed folder.
		const shell = ws.doc.tabs.find((t) => t.id === "shell");
		if (shell) detach(shell.id);
		ws.view = "worktree";
		ws.activate("typed");
		ws.select(ws.tab("typed")!.worktreeId);
	},
});
