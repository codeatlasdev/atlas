import SecretsPanel from "#lib/crew/SecretsPanel.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

const row = (name: string, mode: "lease" | "env", over: Record<string, unknown> = {}) => ({
	name,
	scope: "crewmate",
	mode,
	revoked: false,
	allowPrint: false,
	leases: 0,
	...over,
});

/** A crewmate's secrets: a lease, one in the environment, and one inherited from its group. */
export default scene({
	component: () => import("../InPane.svelte"),
	props: {
		part: SecretsPanel,
		hostKey: HOST,
		owner: { crewmate: "c0" },
		rows: [row("GITHUB_TOKEN", "lease", { leases: 1 }), row("NPM_TOKEN", "env")],
		inherited: [row("SENTRY_DSN", "lease", { scope: "group" })],
		onchange: () => {},
	},
	backend: crewBackend(crewOf(1), [], {
		crew_secret_mode_set: {},
		crew_secret_mode_set_all: {},
		crew_secret_revoke: {},
		crew_secret_restore: {},
		crew_secret_set: {},
		crewmate_secret_set: {},
		group_secret_set: {},
		group_secret_delete: {},
	}),
	setup: () => bootCrew(),
});
