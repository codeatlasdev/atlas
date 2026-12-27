import hygiene from "#lib/__fixtures__/hygiene-report.json";
import report from "#lib/__fixtures__/machine-report.json";
import why from "#lib/__fixtures__/machine-why.json";
import { machine } from "#lib/panel/machine.svelte.ts";
import { scene } from "../scene.ts";
import { backend, loadProjects } from "./common.ts";

export default scene({
	component: () => import("#lib/panel/MachineDrawerBody.svelte"),
	backend: {
		...backend,
		machine_report: report,
		machine_why: why,
		hygiene_report: hygiene,
		cache_clear: { entries: 1, blobs: 1, bytes: 1024 },
	},
	setup: loadProjects,
	open: () => void machine.show(),
});
