import AgentsView from "#lib/components/AgentsView.svelte";
import { mail } from "#lib/mail/mail.svelte.ts";
import { computerBackend, loadComputers, many as talk } from "../computers.ts";
import { scene } from "../scene.ts";

/** 40 messages, the agents by name and the switch. */
export default scene({
	component: () => Promise.resolve({ default: AgentsView }),
	props: { mode: "agents" },
	backend: { ...computerBackend, agent_mail: talk },
	setup: async () => {
		mail.page = "messages";
		await loadComputers();
	},
});
