import GroupConfigDialog from "#lib/crew/workspace/GroupConfigDialog.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

/** A crew group's settings dialog. */
export default scene({
	component: () => Promise.resolve({ default: GroupConfigDialog }),
	props: {
		open: true,
		hostKey: HOST,
		group: {
			id: "g1",
			name: "shop",
			projects: ["github.com/acme/web"],
			members: ["c0", "c1"],
			status: "active",
			defaults: { engine: { kind: "claude" } },
			teams: [],
		},
	},
	backend: crewBackend(crewOf(3), [], {
		group_instructions: { text: "" },
		group_secrets: { names: [], secrets: [] },
		crew_policy_get: {},
		group_defaults_set: {},
		group_instructions_set: {},
		group_projects_set: {},
		group_secret_set: {},
	}),
	setup: () => bootCrew(),
});
