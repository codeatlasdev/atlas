/** A channel of two chats and a crewmate, as hostd says it. */
import { HOST } from "./crew.ts";
import { withFolders } from "./folders.ts";

const member = (item: string, name: string, agent: string, state = "idle") => ({
	item,
	name,
	handle: name.replaceAll(" ", "-"),
	agent,
	state,
});
const claude = member("chat:c-asks", "Claude Code", "claude");
const codex = member("chat:c-done", "Codex", "codex");
const zoro = member(`crewmate:${HOST}/c2`, "Zoro", "omp");

const at = Date.now() - 400_000;
const asked = {
	seq: 1,
	at,
	who: "person",
	text: "Is the release ready to go out?",
	to: [claude.item, codex.item, zoro.item],
};
const first = {
	seq: 2,
	at: at + 20_000,
	who: claude.item,
	name: claude.name,
	text: "Almost. The notes are written, but the changelog still misses the **mobile** fix.",
};

export const running = {
	id: "a1b2",
	name: "Release",
	members: [claude, { ...codex, state: "working" }, { ...zoro, state: "queued" }],
	last: asked.to,
	waiting: 2,
	lines: [asked, first],
};

export const away = {
	...running,
	members: [claude, codex, { ...zoro, state: "off" }],
	waiting: 0,
	lines: [
		asked,
		first,
		{ seq: 3, at: at + 40_000, who: "atlas", name: "Zoro", note: "not_delivered", why: "away" },
		{ seq: 4, at: at + 60_000, who: "person", text: "@Codex can you add it?", to: [codex.item] },
		{
			seq: 5,
			at: at + 90_000,
			who: codex.item,
			name: "Codex",
			text: "Added under **Fixed**. The tests pass.",
		},
	],
};

export const empty = { ...running, members: [claude, codex, zoro], last: [], waiting: 0, lines: [] };

const answer = withFolders.backend.host_call;

export const withChannel = (channel: object, open = true) => ({
	backend: {
		...withFolders.backend,
		host_call: (call: { cmd: string; args?: { host?: string } }) => {
			if (call.cmd === "agents")
				return {
					agents: [
						{
							item: "pane:t1:claude",
							name: "shop/claude",
							engine: "claude",
							project: "/projects/shop",
							worktree: "feat/cart",
						},
						{
							item: "pane:t2:omp",
							name: "shop/omp",
							engine: "omp",
							project: "/projects/shop",
							worktree: null,
						},
					],
				};
			if (!call.args?.host && call.cmd === "info") return { version: "1.5.0", caps: ["folders", "channels"] };
			if (call.cmd === "channel_get") return channel;
			if (call.cmd === "channel_list") return { channels: [channel] };
			// A press: stop, rename, delete, send.
			if (call.cmd.startsWith("channel_")) return channel;
			return answer(call);
		},
	},
	setup: async () => {
		await withFolders.setup();
		const { channels } = await import("#lib/channels/channels.svelte.ts");
		if (open) channels.show("a1b2");
	},
});
