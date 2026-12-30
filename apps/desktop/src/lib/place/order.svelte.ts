/**
 * Owns: the order ⌘1…⌘9 follow, which is the order on screen: the crewmates of the open project first, then the rest of
 * the sidebar's list. Each part publishes itself; the store keeps the two joined.
 */
import { crew } from "#lib/stores/crew.svelte.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";

type Ref = { hostKey: string; crewmateId: string };

const parts: { project: Ref[]; rest: Ref[] } = { project: [], rest: [] };

export function publishOrder(part: keyof typeof parts, refs: Ref[]): void {
	parts[part] = refs;
	const seen = new Set<string>();
	crew.sidebarOrder = [...parts.project, ...parts.rest].filter((r) => {
		const key = crewmateKey(r.hostKey, r.crewmateId);
		return !seen.has(key) && !!seen.add(key);
	});
}
