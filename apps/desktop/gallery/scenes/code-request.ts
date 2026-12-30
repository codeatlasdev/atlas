import { scene } from "../scene.ts";

/** The side that says yes: the characters to compare stand beside Allow. */
export default scene({
	component: () => import("#lib/computers/ComputerRequest.svelte"),
	backend: { computer_confirm: null },
	setup: async () => {
		const { computers } = await import("#lib/computers/computers.svelte.ts");
		computers.requests = [{ request: "r1", name: "build-box", os: "linux", tail: "9f3a1c" }];
	},
});
