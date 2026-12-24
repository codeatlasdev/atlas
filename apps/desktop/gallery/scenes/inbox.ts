import { scene } from "../scene.ts";
import { backend } from "./common.ts";

export default scene({
	component: () => import("#lib/shell/InboxBell.svelte"),
	props: {
		items: [
			{ id: "1", title: "shop: needs you", body: "Which database?", time: "2 min ago", variant: "warning" },
			{ id: "2", title: "shop-cart: done", time: "1 h ago", read: true, variant: "success" },
		],
		onRead: () => {},
		onReadAll: () => {},
		onClear: () => {},
		onSettings: () => {},
	},
	backend,
	// The list is what is on trial: it is behind the bell.
	open: () => document.querySelector<HTMLButtonElement>("#scene button")?.click(),
});
