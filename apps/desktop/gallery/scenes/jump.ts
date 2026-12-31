import { scene } from "../scene.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { crewWaiting } from "#lib/stores/crewWaiting.svelte.ts";
import { jumpItems, refresh } from "#lib/shell/goItems.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { backend, hostd, loadProjects } from "./common.ts";

const chat = (worktreeId: string, label: string, agent: string, state: "idle" | "working" | "waiting") => {
	const tab = ws.openTab(worktreeId, { kind: "chat", label, agent, conversation: `c-${label}` });
	agents.status[tab.id] = { state, agent } as (typeof agents.status)[string];
};

/** ⌘K with chats of two worktrees: one waits for the person, one works, one is done, one has no tab. */
export default scene({
	component: () => import("#lib/components/Palette.svelte"),
	props: { open: true, items: jumpItems },
	backend: {
		...backend,
		// The words of the chats the scene opens: they are the person's, not the app's to translate.
		gallery_words: [
			"Add the coupon field to the cart",
			"Refund webhook retries forever",
			"Upgrade the payment SDK",
			"Nami",
			"Reviews pull requests",
			"shop · Claude Code",
			"shop · omp",
		],
		diag_frontend_error: null,
		host_status: null,
		host_diagnostics: null,
		host_call: hostd({
			fs_read: { data: "", truncated: false },
			// What choosing the crewmate's row opens reads.
			crewmate_tasks: { tasks: [] },
			crew_run_since: { events: [], more: false },
			chat_sessions: {
				more: false,
				sessions: [
					{
						conversation: "old",
						agent: "claude",
						session_id: "s-old",
						cwd: "/projects/shop",
						updated_ms: 1,
						title: "Migrate the invoices table",
					},
				],
			},
		}),
	},
	setup: async () => {
		await loadProjects();
		chat("shop", "Add the coupon field to the cart", "claude", "working");
		chat("shop-cart", "Refund webhook retries forever", "codex", "waiting");
		chat("shop", "Upgrade the payment SDK", "omp", "idle");
		await refresh();
		crewWaiting.mates = [{ hostKey: "", id: "nami", name: "Nami", role: "Reviews pull requests", rank: 0 }];
	},
	open: () => {},
});
