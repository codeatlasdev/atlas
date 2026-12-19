/** Saving the crew policy of a server from its settings page: the one place that asks before Full bypass becomes the default. */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { confirmFullBypass } from "#lib/crew/fullBypass.ts";
import { needsRiskConfirmation, type CrewPolicy } from "#lib/crew/permissionMode.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** Save a policy field; `false` when it was not saved (declined, or refused: a toast says why a refusal happened). */
export async function savePolicy(hostKey: string, patch: Partial<CrewPolicy>): Promise<boolean> {
	// Full bypass as the default of new crewmates is the same trust as putting one in it: name the risk first.
	if (
		patch.default_approval &&
		needsRiskConfirmation(patch.default_approval) &&
		!(await confirmFullBypass())
	) {
		return false;
	}
	try {
		await crew.setPolicy(hostKey, patch);
		return true;
	} catch (e) {
		toast.error(errText(e));
		return false;
	}
}
