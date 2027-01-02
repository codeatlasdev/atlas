/** What most screens ask: two projects of the wire fixture (a repository and one worktree of it) and no settings. */
import { invoke } from "@tauri-apps/api/core";
import views from "#lib/__fixtures__/project-views.json";

const shop = views.detected;
export const projects = [
	shop,
	{
		...shop,
		id: "shop-cart",
		parent: "shop",
		name: "shop-cart",
		branch: "feat/cart",
		root: "/projects/shop-cart",
	},
];

const nothingTidied = { removed: [], moved: [], added: [], kept: [] };

export const backend = {
	system_info: {
		app: { version: "1.5.0", bundle: null, linked_to: null, dev: false },
		cli: { path: "/usr/local/bin/atlas", version: "1.5.0", linked_to: null, error: null, needs_path: false },
	},
	project_init: shop,
	projects_tidy: nothingTidied,
	projects_discover: { roots: [], dirs: 0, unreadable: 0, elapsed_ms: 1, cancelled: false },
	worktree_risk: { kept: null },
	update_channel_get: { channel: "alpha", stage: "", stage_note: "", env_override: false },
	latest_release: null,
	projects_list: projects,
	settings_get: {},
	settings_patch: {},
	worktrees_import: 0,
	project_config: { name: "shop", services: [], actions: [], setup: {}, detected: null },
	live_resync: null,
	// A native panel the person closed.
	pick_path: null,
	pick_files: [],
	clipboard_files: [],
	open_url: null,
	swipe_native: false,
	// The zoom commands read the level when they are registered.
	zoom_set: null,
};

/** The projects the app would have loaded before any of these screens can be opened. */
export async function loadProjects() {
	const [{ store }, { worktrees }] = await Promise.all([
		import("#lib/stores/projects.svelte.ts"),
		import("#lib/stores/worktrees.svelte.ts"),
	]);
	await store.refresh();
	worktrees.sync(store.projects);
}

/**
 * The app's own commands with their own `when`, as the shell registers them. What one would open lives outside the
 * scene, so running it is only recorded: a button bound to a command that is missing or says no still does nothing.
 */
export async function registerCommands() {
	const [{ register }, { shellCommands }] = await Promise.all([
		import("#lib/keymap.svelte.ts"),
		import("#lib/shell/commands.svelte.ts"),
	]);
	register(shellCommands().map((c) => ({ ...c, run: () => void invoke(`gallery:${c.id}`) })));
}

/**
 * `host_call` answered per hostd command; one a scene does not name fails like any other unknown command. Every screen
 * may ask `info` for hostd's health (`hostHealth.svelte.ts`): it is well unless the scene says otherwise.
 */
export const hostd =
	(named: Record<string, unknown>) =>
	({ cmd }: { cmd: string }) => {
		const answers: Record<string, unknown> = {
			info: { parts_off: [] },
			mobile_devices: { devices: [] },
			chat_list: { chats: [] },
			running_list: { running: [] },
			fs_read: { data: "", truncated: false },
			...named,
		};
		if (!(cmd in answers)) throw new Error(`gallery: no answer for hostd ${cmd}`);
		return answers[cmd];
	};
