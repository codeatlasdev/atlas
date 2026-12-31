/** A server that is being updated: the picture on top, what was last read under it. */
import { HOST, mate } from "../crew.ts";
import { running, serverHome } from "../serverHome.ts";

export default serverHome([running(0), mate(3)], {
	after: async () => {
		const { crew } = await import("#lib/stores/crew.svelte.ts");
		const i = crew.servers.findIndex((h) => h.key === HOST);
		crew.servers[i] = { ...crew.servers[i], ok: false, conn: "updating" };
	},
});
