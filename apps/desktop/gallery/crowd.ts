/** The owner's own case (2026-12-29): one project, sixty worktrees, a handful of agents, one of them typed by hand. */
import { backend, hostd, loadProjects, projects } from "./scenes/common.ts";

const [shop] = projects;
const names = [
	"batch",
	"status",
	"guard-grant",
	"fix-layout",
	"release",
	"chat-events",
	"chat-view",
	"chat-cli",
	"mobile-agents",
	"term-return",
];
export const crowd = [
	shop!,
	...Array.from({ length: 60 }, (_, i) => {
		const name = `${names[i % names.length]}-${i + 1}`;
		return {
			...shop!,
			id: `wt${i}`,
			parent: "shop",
			name,
			branch: `feat/${name}`,
			root: `/projects/${name}`,
		};
	}),
];

const now = Date.now();
const agent = (id: string, worktreeId: string, more: object, st: object) => ({
	tab: {
		id,
		worktreeId,
		kind: "terminal" as const,
		label: "omp",
		agent: "omp",
		pty: `p-${id}`,
		createdAt: now - 9e6,
		...more,
	},
	st: {
		agent: "omp",
		session_id: id,
		session_file: null,
		model: null,
		prompt: null,
		last_message: null,
		updated_at: now,
		worktree_id: worktreeId,
		tab_id: id,
		...st,
	},
});
const list = [
	agent(
		"typed",
		"wt12",
		{ label: "Terminal", typed: true },
		{
			state: "working",
			state_started_at: now - 65_000,
			title: "Fix desktop UI bugs and startup speed",
			work_dir: "/projects/shop",
			last_message:
				"The two halves of the button have different heights. Checking whether the fault is ours or the kit's.",
		},
	),
	agent(
		"asks",
		"wt4",
		{ agent: "claude", label: "Claude" },
		{
			agent: "claude",
			state: "blocked",
			state_started_at: now - 340_000,
			title: "Release notes for alpha.34",
			last_message: "Allow: git push origin feat/release-5",
		},
	),
	agent(
		"done",
		"wt7",
		{ agent: "codex", label: "Codex" },
		{
			agent: "codex",
			state: "done",
			state_started_at: now - 2_400_000,
			title: "Chat command line",
			last_message: "All 41 tests pass. The help text says where the file goes.",
		},
	),
	agent("idle", "shop", {}, { state: "idle", state_started_at: now - 9_000_000, title: null }),
];

export const crowdBackend = {
	...backend,
	projects_list: crowd,
	agent_status_all: Object.fromEntries(list.map((x) => [x.tab.id, x.st])),
	host_call: hostd({
		fs_read: { data: "", truncated: false },
		chat_sessions: { sessions: [], more: false },
		pty_create: {},
	}),
	computers_list: [],
	// Some copies hold work, most hold nothing: what the project's page tells apart.
	worktree_risk: ({ id }: { id: string }) => ({
		kept: id === "wt2" || id === "wt9" ? "dirty" : id === "wt3" ? "unpushed" : null,
	}),
	agent_mail: [],
	agent_names: [],
	agent_quiet: false,
};

export async function crowded(view: "worktree" | "agents" | "project" | "waiting" = "worktree") {
	await loadProjects();
	const [{ store }, { ws }, { agents }] = await Promise.all([
		import("#lib/stores/projects.svelte.ts"),
		import("#lib/stores/workspace.svelte.ts"),
		import("#lib/stores/agents.svelte.ts"),
	]);
	for (const { tab, st } of list) {
		const { worktreeId, createdAt, ...rest } = tab;
		Object.assign(ws.openTab(worktreeId, rest), { createdAt });
		agents.status[tab.id] = st as never;
	}
	// A plain terminal, in a copy of its own: it is a row like the others.
	ws.openTab("wt9", { id: "shell", kind: "terminal", label: "Terminal", pty: "p-shell" });
	// Each copy was last used at its own time.
	ws.doc.worktrees.forEach((w, i) => (w.lastActivityAt = now - i * 3_600_000));
	const past = ["done", "working", "idle"].map((state, i) => ({
		ts: now - (i + 2) * 5e6,
		worktreeId: `wt${i + 20}`,
		tabId: `gone${i}`,
		agent: "omp",
		state,
		text: "**Correction:** the check that failed no longer blocks the merge, but I had not explained why.",
	}));
	ws.doc.feed = [...past, ...past.map((e) => ({ ...e, ts: e.ts - 1000, state: "working" }))];
	store.selected = "shop";
	ws.view = view;
	store.loaded = true;
}
