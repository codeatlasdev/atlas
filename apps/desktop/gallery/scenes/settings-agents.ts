import custom from "#lib/__fixtures__/custom-agent.json";
import { agents } from "#lib/stores/agents.svelte.ts";
import { quick } from "#lib/stores/quick.svelte.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";
import AgentSettings from "#lib/components/AgentSettings.svelte";

const settings: Record<string, unknown> = {
	customAgents: custom.customAgents,
	quickCommands: [{ id: "q1", label: "Run tests", command: "bun test", kind: "terminal", scope: "global" }],
};

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: AgentSettings },
	backend: {
		...backend,
		settings_get: () => settings,
		settings_patch: ({ patch }: { patch: Record<string, unknown> }) => Object.assign(settings, patch),
		dock_prefs: { enabled: false },
		dock_prefs_set: ({ prefs }: { prefs: unknown }) => prefs,
		agent_list: [
			{
				id: "omp",
				label: "omp",
				installed: true,
				path: "/usr/bin/omp",
				version: "1.0",
				custom: false,
				chat: true,
			},
		],
	},
	setup: () => Promise.all([loadProjects(), agents.refresh(), quick.init()]),
});
