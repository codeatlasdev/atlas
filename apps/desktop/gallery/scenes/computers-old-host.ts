import ComputersPage from "#lib/place/ComputersPage.svelte";
import wire from "#lib/__fixtures__/hostd-wire.json";
import { Refusal } from "../backend.ts";
import { scene } from "../scene.ts";
import { hostd } from "./common.ts";
import base from "./computers-none.ts";

/** A terminal host still running from before the app: it does not know `computer_list`. */
const refused = () => {
	throw new Refusal(wire.rejections.find((r) => typeof r !== "string" && r.code === "hostd.unknown_command"));
};

export default scene({
	...base,
	props: { part: ComputersPage },
	backend: {
		...base.backend,
		// `info` is a command every host has: the computer's own name still shows.
		host_call: hostd({ info: { hostname: "work-pc", parts_off: [] } }),
		computers_list: refused,
		computer_access: refused,
		host_restart: null,
	},
});
