import { scene } from "../scene.ts";
import { backend } from "./common.ts";
import ShellLinks from "#lib/components/settings/ShellLinks.svelte";

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: ShellLinks },
	backend: {
		...backend,
		shell_info: {
			configured: null,
			installed: ["/bin/zsh", "/bin/bash"],
			probe: { shell: "/bin/zsh", source: "account", flags: "-ilc", error: null, took_ms: 120 },
			path: ["/usr/local/bin", "/usr/bin"],
			tools: [
				["node", "/usr/local/bin/node"],
				["bun", "/usr/local/bin/bun"],
				["docker", null],
			],
		},
		shell_set: null,
	},
});
