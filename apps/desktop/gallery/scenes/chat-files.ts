import menus from "#lib/__fixtures__/chat-commands.json";
import ChatTab from "#lib/components/ChatTab.svelte";
import { saveDraft } from "#lib/chat/draft.ts";
import { withFiles } from "#lib/chat/files.ts";
import { scene } from "../scene.ts";
import { backend, hostd, loadProjects } from "./common.ts";

/** A small screen as a picture: the box and the thread have something with a shape to show. */
function drawn(width: number, height: number, hue: number): string {
	const canvas = Object.assign(document.createElement("canvas"), { width, height });
	const c = canvas.getContext("2d")!;
	c.fillStyle = `hsl(${hue} 45% 92%)`;
	c.fillRect(0, 0, width, height);
	c.fillStyle = `hsl(${hue} 55% 45%)`;
	c.fillRect(0, 0, width, height / 8);
	for (let i = 0; i < 4; i++)
		c.fillRect(width / 12, height * (0.25 + i * 0.17), width * (0.8 - i * 0.12), height / 16);
	return canvas.toDataURL("image/png");
}
const SHOT = "/Users/ana/Downloads/CleanShot 2026-12-31 at 18.38.30@2x.png";
const shot = drawn(960, 600, 250).split(",")[1]!;

const line = (seq: number, turn: string, event: Record<string, unknown>, extra = {}) => ({
	ev: "chat_run",
	conversation: "c9",
	gen: 1,
	seq,
	turn,
	ts: Math.floor(Date.now() / 1000) - 240 + seq,
	event,
	...extra,
});
const events = [
	line(
		1,
		"a",
		{ type: "phase", phase: "running" },
		{
			prompt: {
				client_id: "a",
				text: withFiles("The total is wrong when a coupon expires. Compare with the plan.", [
					"/Users/ana/Documents/Plano de cupons.pdf",
					"/Users/ana/notes/cart.md",
				]),
				images: [{ hash: "h1", media: "image/png", width: 960, height: 600, bytes: 9000, origin: "person" }],
			},
		},
	),
	line(2, "a", {
		type: "message",
		id: "m1",
		text: `Fixed. This is the cart now:\n\n![The cart with an expired coupon](${SHOT.replaceAll(" ", "%20")})\n\nThe report is in \`/tmp/report.html\`.`,
		last: true,
		truncated: false,
	}),
	line(3, "a", { type: "phase", phase: "done" }),
];
/** `fs_*` of the files above. */
const onDisk = ({ cmd, args }: { cmd: string; args: { path: string; max?: number; offset?: number } }) => {
	const bytes = args.path === SHOT ? atob(shot) : "x";
	if (cmd === "fs_stat") return { kind: "file", size: bytes.length, mtime: 1 };
	const from = args.offset ?? 0;
	return { data: btoa(bytes.slice(from, from + (args.max ?? bytes.length))), truncated: false };
};
const answer = (named: Record<string, unknown>) => (call: { cmd: string; args: { path: string } }) =>
	call.cmd.startsWith("fs_") ? onDisk(call) : hostd(named)(call);

/** Files in a message: pictures and links in the box, the same in what was sent, a picture and a path in the answer. */
export default scene({
	component: () => Promise.resolve({ default: ChatTab }),
	props: {
		tab: {
			id: "t1",
			worktreeId: "shop",
			kind: "chat",
			conversation: "c9",
			agent: "omp",
			label: "omp",
		},
	},
	backend: {
		agent_mail: [],
		agent_names: [],
		agent_quiet: false,
		...backend,
		git_files: [],
		git_status: { branch: "main", upstream: null, ab: null, entries: [] },
		git_diff: { files: [], base: null },
		path_locate: { root: "/projects/shop", standalone: true },
		host_call: answer({
			chat_open: {
				conversation: "c9",
				agent: "omp",
				cwd: "/projects/shop",
				running: false,
				released: false,
				capabilities: { steer: true, models: true, effort: true, modes: true, images: true, terminal: true },
				options: { model: "opus", mode: "default", modes: ["default", "plan"] },
				queue: { items: [], paused: false },
				draft: null,
				asks: [],
			},
			chat_since: { gen: 1, seq: 3, events },
			chat_models: { engines: { omp: { status: "ok", models: [{ id: "opus", label: "Opus" }] } } },
			chat_draft: {},
			chat_commands: menus.claude,
			chat_sessions: { sessions: [], more: false },
			chat_send: { state: "accepted", queued: false },
			chat_steer: {},
			chat_stop: {},
			chat_release: { session_id: null, argv: ["omp"], cwd: "/projects/shop" },
			chat_picture: { data: shot, media: "image/png" },
			chat_picture_put: { hash: "h2" },
		}),
	},
	setup: async () => {
		await loadProjects();
		saveDraft("c9", {
			text: withFiles("Now do the same for the phone", [
				"/Users/ana/shop/web/index.ts",
				"/Users/ana/shop/phone/index.ts",
				"/Users/ana/Documents/Contrato de prestação de serviços assinado versão final 2.docx",
			]),
			images: [
				{ id: "p1", name: "cart.png", url: drawn(1200, 700, 200) },
				{ id: "p2", name: "phone.png", url: drawn(400, 800, 20) },
			],
		});
	},
	frame: "frame-chat",
});
