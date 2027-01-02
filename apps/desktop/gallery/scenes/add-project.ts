import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

/** "Add project" with other computers and a saved host: where is it. */
export default scene({
	component: () => import("#lib/computers/AddProject.svelte"),
	backend: {
		...computerBackend,
		settings_get: { sshHosts: [{ alias: "deploy@a-host-saved-before-with-a-long-name" }] },
		ssh_status: {},
		// "Clone a repository" leads to its step.
		host_call: ({ cmd }: { cmd: string }) =>
			cmd === "info"
				? { caps: ["clone"] }
				: cmd === "clone_plan"
					? { parent: "/Users/ana/Projects" }
					: { state: "no_gh", repos: [] },
	},
	setup: async () => {
		await loadComputers();
		const { loadHosts } = await import("#lib/computers/sshHosts.svelte.ts");
		await loadHosts();
		const { computers } = await import("#lib/computers/computers.svelte.ts");
		computers.addThere = { from: undefined };
	},
});
