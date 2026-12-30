import { scene } from "../scene.ts";

/** "Add a device, Computer" on a crew server: the short code first, the long link behind. */
export default scene({
	component: () => import("#lib/crew/settings/ComputerPair.svelte"),
	props: () => ({
		pairing: {
			p: {
				node_id: "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809",
				code: "012345",
				expires_in_s: 120,
				addrs: [],
				relay_url: null,
				hostname: "ship",
				short_code: "K7QF2-M9XTP",
				short_expires_in_s: 600,
			},
			at: Date.now(),
		},
		now: Date.now(),
		busy: false,
		error: null,
		onstart: () => {},
	}),
	backend: {},
});
