/**
 * The phones of a crew server's Devices block: which ones are listed, which one just paired, and what a phone that
 * replaces another inherits. Pure, so the rules are bun-testable.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { isGenericName, sortDevices, type Device, type Scope } from "#lib/settings/mobile.ts";

/** The phones of a reply, one per node id (the lists are keyed by it; a node is paired once). */
export const parseDevices = (devices: Device[]): Device[] => dedupeBy(devices, (d) => d.node_id);

/** The phones that still have access, the one connected or seen last first. */
export const livePhones = (devices: Device[]): Device[] => sortDevices(devices.filter((d) => !d.revoked));

/** The phone that is listed now and was not in `before` (node ids): the one that used the code. */
export function newcomer(before: ReadonlySet<string>, now: Device[]): Device | undefined {
	return now.find((d) => !d.revoked && !before.has(d.node_id));
}

/** What the new phone takes from the one it replaces: its name (unless that was only the generic one) and its scopes. */
export function inherits(old: Pick<Device, "name" | "scopes">): { name: string | null; scopes: Scope[] } {
	return { name: isGenericName(old.name) ? null : old.name.trim(), scopes: [...old.scopes] };
}
