/** The scenes of the strip above Settings: projects, then one tile per crew server. */
import { scene, type Scene } from "./scene.ts";
import { backend, hostd, loadProjects, projects } from "./scenes/common.ts";

const project = (id: string, order: number, more: object = {}) => ({
	...projects[0]!,
	id,
	name: id,
	root: `/projects/${id}`,
	running: false,
	pinned: false,
	order,
	...more,
});

const mate = (id: string, state: string) => ({ id, name: id, role: "", agent: "omp", state, queued: 0 });
const server = (name: string, more: object = {}) => ({
	key: `ssh:atlas-crew@${name}`,
	name: `atlas-crew@${name}`,
	ok: true,
	conn: "ok",
	crewmates: [] as object[],
	...more,
});
/** One that waits for the person and one that does not answer. */
export const twoServers = [
	server("harbor", { crewmates: [mate("nami", "needs_you"), mate("zoro", "working")] }),
	server("an-old-server-under-the-stairs", { ok: false, conn: "unreachable" }),
];

/** The "+" sits on the lines of the tiles beside it: a console error fails the scene. */
function checkAligned() {
	const timer = setInterval(() => {
		const tiles = document.querySelectorAll(".space");
		const box = document.querySelector(".row .side-add .box");
		if (!box || !tiles.length) return;
		clearInterval(timer);
		const middle = (e: Element) => e.getBoundingClientRect().top + e.getBoundingClientRect().height / 2;
		const top = (e: Element) => e.getBoundingClientRect().top;
		const tile = tiles[0]!;
		const off = Math.abs(middle(box) - middle(tile.querySelector(".face")!));
		const words = Math.abs(
			top(box.parentElement!.querySelector(".text")!) - top(tile.querySelector(".name")!),
		);
		if (off > 0.5 || words > 0.5) console.error(`the "+" is off: centre ${off}px, word ${words}px`);
	}, 100);
}

export function strip(names: string[], servers: object[], folded = false): Scene {
	const list = names.map((id, i) => project(id, i));
	return scene({
		component: () => import("./InStrip.svelte"),
		backend: {
			...backend,
			projects_list: list,
			projects_arrange: null,
			projects_pin: null,
			host_call: hostd({ fs_read: { data: "", truncated: false } }),
		},
		setup: async () => {
			await loadProjects();
			const [{ store }, { crew }, { docks }] = await Promise.all([
				import("#lib/stores/projects.svelte.ts"),
				import("#lib/stores/crew.svelte.ts"),
				import("#lib/stores/docks.svelte.ts"),
			]);
			crew.servers = [
				{ key: "", name: "This computer", crewmates: [], ok: true },
				...(servers as typeof crew.servers),
			];
			store.selected = names[0] ?? null;
			docks.spacesCollapsed = folded;
			// What the app remembers of last time.
			docks.stripServers = (servers as { key: string; name: string }[]).map((s) => ({
				key: s.key,
				name: s.name.slice(s.name.indexOf("@") + 1),
			}));
			if (!folded) checkAligned();
		},
	});
}
