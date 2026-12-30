/** Several computers and agents that talk, as the desktop shell answers them: shared by the scenes that show them. */
import computersFixture from "#lib/__fixtures__/computers-scene.json";
import mailFixture from "#lib/__fixtures__/agent-mail-scene.json";
import type { Computer } from "#lib/computers/types.ts";
import type { AgentMail } from "#lib/mail/types.ts";
import { backend, loadProjects, projects } from "./scenes/common.ts";

export const all = computersFixture as Computer[];
export const names = mailFixture.names;

/** Times as if the messages were of the last minutes. */
const shift = Date.now() - Math.max(...mailFixture.mail.map((x) => x.at)) - 60_000;
export const mail = (mailFixture.mail as AgentMail[]).map((x) => ({ ...x, at: x.at + shift }));

export const many = Array.from({ length: 40 }, (_, i) => {
	const x = mail[i % mail.length]!;
	const round = Math.floor(i / mail.length);
	return {
		...x,
		id: `${x.id}-${round}`,
		...(x.reply_to ? { reply_to: `${x.reply_to}-${round}` } : {}),
		at: x.at - (4 - round) * 600_000,
	};
});

/** The shop's copy on build-box, and a project that is only on it. */
export const placed = [
	...projects.map((p) => ({ ...p, computer: "n-mac", key: "github.com/acme/shop" })),
	{
		...projects[0],
		id: "shop-box",
		name: "shop",
		root: "/home/deploy/shop",
		computer: "n-build",
		key: "github.com/acme/shop",
		branch: "main",
	},
	{
		...projects[0],
		id: "docs-win",
		name: "documentation-of-the-shop-platform",
		root: "C:/code/docs",
		computer: "n-win",
		key: "github.com/acme/docs",
		branch: "main",
	},
];

export const computerBackend = {
	...backend,
	computers_list: all,
	computer_access: [
		{ id: "n-build", name: "build-box", since: Date.now() - 86_400_000 * 9, last_seen: Date.now() - 120_000 },
		{
			id: "n-old",
			name: "old-ubuntu-server-under-the-stairs",
			since: Date.now() - 86_400_000 * 40,
			last_seen: Date.now() - 86_400_000 * 3,
		},
	],
	computer_retry: null,
	computer_add: all[1],
	computer_rename: null,
	computer_remove: null,
	computer_revoke: null,
	computer_share: { code: "atlas1-k7f3q9x2m4n8b6v1c5z0a3s7d9f2g4h6j8l1", expires_at: Date.now() + 299_000 },
	computer_share_cancel: null,
	computer_confirm: null,
	computer_folders: [
		{ path: "/home/deploy/shop", git: true, name: "shop" },
		{ path: "/home/deploy/notes", git: false, name: "notes" },
	],
	projects_add_on: placed[0],
	agent_mail: mail,
	agent_names: names,
	agent_quiet: false,
	agent_quiet_set: null,
};

/** What the app has read before any of these screens is opened. */
export async function loadComputers() {
	const { load } = await import("#lib/computers/actions.ts");
	await loadProjects();
	await load();
}
