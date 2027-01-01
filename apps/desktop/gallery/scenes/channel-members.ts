import NewChannel from "#lib/channels/NewChannel.svelte";
import { empty, withChannel } from "../channel.ts";
import { scene } from "../scene.ts";

const base = withChannel(empty, false);

/** Who is in a channel that exists: one of them has its chat closed and is still listed. */
export default scene({
	component: () => import("../InProject.svelte"),
	props: { part: NewChannel },
	...base,
	open: () =>
		void import("#lib/channels/channels.svelte.ts").then(async ({ channels }) => {
			const { store } = await import("#lib/stores/projects.svelte.ts");
			const ask = () => {
				const root = store.current?.root;
				if (root)
					channels.edit(root, {
						id: "a1b2",
						name: "Release",
						members: [
							{
								item: "chat:c-done",
								name: "Chat command line",
								handle: "Chat",
								agent: "codex",
								state: "idle",
							},
							{
								item: "chat:c-gone",
								name: "Checkout v2",
								handle: "Checkout",
								agent: "claude",
								state: "ended",
							},
						],
						last: [],
						waiting: 0,
					});
				else setTimeout(ask, 50);
			};
			ask();
		}),
});
