import activity from "#lib/__fixtures__/mobile-activity.json";
import pair from "#lib/__fixtures__/mobile-pair-start.json";
import devices from "#lib/__fixtures__/mobile-devices.json";
import { scene } from "../scene.ts";
import { backend, hostd } from "./common.ts";
import MobileSettings from "#lib/components/MobileSettings.svelte";

export default scene({
	// As the Settings dialog shows it.
	component: () => import("#lib/settings/PageGate.svelte"),
	props: { page: MobileSettings },
	backend: {
		...backend,
		host_call: hostd({
			mobile_devices: { devices },
			mobile_pair_start: pair,
			mobile_activity: { activity },
		}),
	},
});
