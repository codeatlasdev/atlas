import { scene } from "../scene.ts";
import { backend, hostd, loadProjects, projects } from "./common.ts";

/**
 * The strip at the foot of the sidebar with everything a project can be doing: an agent at work with its services up, two
 * that wait for the person, a stack that failed, one that starts, work that ended unseen, and a quiet one.
 */
const project = (id: string, more: object = {}) => ({
	...projects[0]!,
	id,
	name: id,
	root: `/projects/${id}`,
	running: false,
	pinned: false,
	...more,
});
const list = [
	project("shop", { pinned: true, order: 0, running: true }),
	project("api", { pinned: true, order: 1, running: true }),
	project("billing", { order: 2, running: true }),
	project("site", { order: 3 }),
	project("orbit-studio", { order: 4, running: true }),
	project("docs", { order: 5 }),
];
const agents: [project: string, state: string][] = [
	["shop", "working"],
	["shop", "idle"],
	["api", "waiting"],
	["api", "blocked"],
	["billing", "working"],
	["site", "done"],
];
const stacks: Record<string, string[]> = {
	shop: ["running", "running"],
	api: ["running"],
	billing: ["running", "failed"],
	"orbit-studio": ["running", "starting"],
};

export default scene({
	component: () => import("#lib/shell/SpaceDots.svelte"),
	backend: {
		...backend,
		projects_list: list,
		projects_arrange: null,
		projects_pin: null,
		host_call: hostd({ fs_read: { data: "", truncated: false } }),
	},
	setup: async () => {
		await loadProjects();
		const [{ store }, { ws }, { agents: state }] = await Promise.all([
			import("#lib/stores/projects.svelte.ts"),
			import("#lib/stores/workspace.svelte.ts"),
			import("#lib/stores/agents.svelte.ts"),
		]);
		for (const [i, [worktreeId, st]] of agents.entries()) {
			const id = `a${i}`;
			Object.assign(
				ws.openTab(worktreeId, { id, kind: "terminal", label: "omp", agent: "omp", pty: `p-${id}` }),
				{ createdAt: Date.now() },
			);
			state.status[id] = {
				agent: "omp",
				state: st,
				state_started_at: Date.now(),
				updated_at: Date.now(),
			} as never;
		}
		for (const [id, states] of Object.entries(stacks))
			store.live[id] = {
				...store.live[id]!,
				mode: "up",
				services: states.map((s, i) => ({ name: `s${i}`, state: s })) as never,
			};
		// The empty state has no projects at all.
		const site = ws.worktree("site");
		if (site) site.unread = true;
		store.selected = "shop";
	},
});
