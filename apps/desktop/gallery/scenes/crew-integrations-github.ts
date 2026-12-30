import fixture from "../../../../testdata/crew/crew_github_status.json" with { type: "json" };
import { scene } from "../scene.ts";
import { bootCrew, crewBackend, crewOf } from "../crew.ts";

/** Integrations → GitHub: what one crew server's connection can do, here with a repository the account can only read. */
export default scene({
	component: () => import("#lib/crew/IntegrationsCatalog.svelte"),
	props: { open: true, detail: "github", onclose: () => {}, ondetail: () => {} },
	backend: crewBackend(crewOf(3), [], { crew_github_status: fixture.read_only }),
	setup: () => bootCrew(),
});
