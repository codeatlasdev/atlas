import AgentsView from "#lib/components/AgentsView.svelte";
import { mail } from "#lib/mail/mail.svelte.ts";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

/** Messages stopped, and none yet. */
export default scene({
	component: () => Promise.resolve({ default: AgentsView }),
	props: { mode: "agents" },
	backend: { ...computerBackend, agent_mail: [], agent_names: [], agent_quiet: true },
	setup: async () => {
		mail.page = "messages";
		await loadComputers();
	},
});
