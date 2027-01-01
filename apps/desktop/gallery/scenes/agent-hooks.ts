import AgentHooks from "#lib/components/settings/AgentHooks.svelte";
import { agents } from "#lib/stores/agents.svelte.ts";
import { scene } from "../scene.ts";
import { backend, hostd } from "./common.ts";

const agent = (id: string, label: string) => ({
	id,
	label,
	installed: true,
	path: `/usr/bin/${id}`,
	version: "1.0",
	custom: false,
	chat: true,
});

/** Settings > Integrations > Agent hooks: one agent with its hooks on, one without. */
export default scene({
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: AgentHooks },
	backend: {
		...backend,
		host_call: hostd({ exec: { code: 0, stdout: "", stderr: "", timed_out: false } }),
		agent_list: [agent("omp", "omp"), agent("claude", "Claude Code")],
		agent_integrations: {
			agents: [
				{ id: "omp", label: "omp", state: "ok" },
				{ id: "claude", label: "Claude Code", state: "missing" },
			],
		},
	},
	setup: async () => {
		await agents.refresh();
		await agents.checkIntegrations();
	},
});
