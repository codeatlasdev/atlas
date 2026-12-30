import AwayNotice from "#lib/computers/AwayNotice.svelte";
import { computerBackend, loadComputers } from "../computers.ts";
import { scene } from "../scene.ts";

export default scene({
	component: () => Promise.resolve({ default: AwayNotice }),
	props: { id: "n-win" },
	backend: computerBackend,
	setup: loadComputers,
});
