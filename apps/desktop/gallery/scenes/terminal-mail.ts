import TabMail from "#lib/mail/TabMail.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

export default scene({
	component: () => Promise.resolve({ default: TabMail }),
	props: {
		tab: { id: "p2", pty: "p2", worktreeId: "shop", kind: "terminal", agent: "codex", label: "Codex" },
		onall: () => {},
	},
	backend: computerBackend,
	setup: async () => {
		await loadComputers();
		const { mail } = await import("#lib/mail/mail.svelte.ts");
		await mail.load();
	},
});
