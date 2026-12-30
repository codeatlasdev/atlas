import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

export default scene({
	component: () => import("#lib/computers/ComputerRequest.svelte"),
	backend: computerBackend,
	setup: loadComputers,
	open: () =>
		void import("#lib/computers/computers.svelte.ts").then(({ computers }) => {
			computers.requests = [{ request: "r1", name: "PC do trabalho", os: "windows" }];
		}),
});
