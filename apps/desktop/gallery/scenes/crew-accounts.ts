import AccountsCard from "#lib/crew/accounts/AccountsCard.svelte";
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf, HOST } from "../crew.ts";

/** A crew server's engine accounts: one ready, one waiting for its sign-in. */
export default scene({
	component: () => import("../InPane.svelte"),
	props: { part: AccountsCard, hostKey: HOST },
	backend: crewBackend(crewOf(1), [], {
		crew_engine_status: {
			isolated: false,
			engines: [
				{
					engine: "claude",
					accounts_supported: true,
					accounts: [
						{ id: "default", label: "", kind: "subscription", default: true, state: "ready" },
						{ id: "work", label: "Work", kind: "api_key", state: "needs_signin" },
					],
				},
			],
		},
	}),
	setup: () => bootCrew(),
});
