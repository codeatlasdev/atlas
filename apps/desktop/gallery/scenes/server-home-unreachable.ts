/** A server that stopped answering after it was read. */
import { HOST, mate } from "../crew.ts";
import { running, serverHome } from "../serverHome.ts";

export default serverHome([running(0), mate(3)], {
	after: async () => {
		const { crew } = await import("#lib/stores/crew.svelte.ts");
		const i = crew.servers.findIndex((h) => h.key === HOST);
		crew.servers[i] = { ...crew.servers[i], ok: false, conn: "unreachable", error: "connection timed out" };
	},
});
