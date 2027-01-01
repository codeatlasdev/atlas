import NewChannel from "#lib/channels/NewChannel.svelte";
import { empty, withChannel } from "../channel.ts";
import { scene } from "../scene.ts";

const base = withChannel(empty, false);

/** A new channel from a folder: its name and who is in it are there already. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: NewChannel },
	...base,
	open: () =>
		void import("#lib/channels/channels.svelte.ts").then(async ({ channels }) => {
			const { store } = await import("#lib/stores/projects.svelte.ts");
			const ask = () => {
				const root = store.current?.root;
				if (root) channels.create(root, ["chat:c-asks", "chat:c-done"], "Release");
				else setTimeout(ask, 50);
			};
			ask();
		}),
});
