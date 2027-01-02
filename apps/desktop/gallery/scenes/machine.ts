import hygiene from "#lib/__fixtures__/hygiene-report.json";
import report from "#lib/__fixtures__/machine-report.json";
import why from "#lib/__fixtures__/machine-why.json";
import { machine } from "#lib/panel/machine.svelte.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

// The room the list of what runs had last time.
localStorage.setItem("atlas.place.peopleRoom.running", "204");

export default scene({
	component: () => import("#lib/panel/MachineDrawerBody.svelte"),
	backend: {
		...backend,
		machine_report: report,
		machine_why: why,
		hygiene_report: hygiene,
		host_call: ({ cmd }: { cmd: string }) =>
			cmd === "running_list"
				? {
						running: [
							{
								kind: "terminal",
								id: "p1",
								cwd: "/projects/shop",
								project: "/projects/shop",
								agent: undefined,
								argv: ["/bin/zsh"],
								title: "vite dev",
								state: "running",
								mem: 412_000_000,
								cpu: 12,
								started_ms: Date.now() - 7_200_000,
								can_suspend: false,
							},
							{
								kind: "chat",
								id: "c1",
								cwd: "/projects/shop",
								project: "/projects/shop",
								agent: "omp",
								title: "Release notes for alpha.36",
								state: "idle",
								mem: 310_000_000,
								cpu: 0,
								started_ms: Date.now() - 900_000,
								can_suspend: true,
							},
						],
					}
				: {},
		host_pty_list: [],
		cache_clear: { entries: 1, blobs: 1, bytes: 1024 },
	},
	setup: loadProjects,
	open: () => void machine.show(),
});
