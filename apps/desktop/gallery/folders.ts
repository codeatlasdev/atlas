/** A project whose person keeps chats and crewmates in folders. */
import views from "#lib/__fixtures__/project-views.json";
import { HOST } from "./crew.ts";
import { withTeam } from "./place.ts";
import { registerCommands } from "./scenes/common.ts";

const root = views.detected.root;
const list = [
	{
		id: "f1",
		project: root,
		name: "Release",
		color: "blue",
		icon: "rocket",
		collapsed: false,
		items: ["chat:c-asks", "chat:c-done", `crewmate:${HOST}/c2`],
	},
	{
		id: "f2",
		project: root,
		name: "Checkout bugs",
		color: "red",
		icon: "bug",
		collapsed: true,
		items: ["chat:c-typed"],
	},
	{ id: "f3", project: root, name: "Ideas", collapsed: false, items: [] },
];

const answer = withTeam.backend.host_call;

export const withFolders = {
	backend: {
		...withTeam.backend,
		host_call: (call: { cmd: string; args?: { host?: string } }) => {
			if (!call.args?.host && call.cmd === "info") return { version: "1.5.0", caps: ["folders"] };
			if (call.cmd === "project_folder_list") return { folders: list };
			// A press on a folder: closing it, the menu's choices.
			if (call.cmd.startsWith("project_folder_")) return {};
			return answer(call);
		},
	},
	setup: async () => {
		await withTeam.setup();
		const { folders } = await import("#lib/folders/folders.svelte.ts");
		// What the app remembers of last time, so the folders have their place before hostd answers.
		folders.supported = true;
		folders.remember(root, list);
		const { ws } = await import("#lib/stores/workspace.svelte.ts");
		for (const tab of ws.doc.tabs) if (tab.agent) tab.conversation = `c-${tab.id}`;
		await registerCommands();
	},
};
