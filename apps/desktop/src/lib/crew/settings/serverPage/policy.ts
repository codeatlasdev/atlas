/** Saving the crew policy of a server from its settings page. */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import type { CrewPolicy } from "#lib/crew/permissionMode.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** Save a policy field; `false` when it was refused (a toast says why). */
export async function savePolicy(hostKey: string, patch: Partial<CrewPolicy>): Promise<boolean> {
	try {
		await crew.setPolicy(hostKey, patch);
		return true;
	} catch (e) {
		toast.error(errText(e));
		return false;
	}
}
