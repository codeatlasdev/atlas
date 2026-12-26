/**
 * Secrets as leases (R8, #705), as the settings call them: a secret is `lease` (an agent reads it one operation at a time,
 * audited with its task) or `env` (in the agent's environment, as every secret was before). Hostd sends names and state,
 * never a value; a server from before this change answers `group_secrets` with `names` only and has no
 * `crewmate_secrets`, and the controls then stay hidden. The wire shapes are `testdata/crew/crew_secrets.json`,
 * written by a real hostd (`UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::secrets`).
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";

export type SecretMode = "lease" | "env";

/** One secret as hostd lists it. */
export interface SecretRow {
	name: string;
	scope: "crewmate" | "group";
	mode: SecretMode;
	revoked: boolean;
	allowPrint: boolean;
	/** Live leases (tasks that hold one now). */
	leases: number;
	description?: string;
}

/** Whose secrets: a crewmate's own or a group's. */
export type SecretOwner = { crewmate: string } | { group: string };

const asRow = (x: unknown): SecretRow | null => {
	const s = x as Record<string, unknown> | null;
	if (!s || typeof s.name !== "string") return null;
	return {
		name: s.name,
		scope: s.scope === "group" ? "group" : "crewmate",
		mode: s.mode === "env" ? "env" : "lease",
		revoked: s.revoked === true,
		allowPrint: s.allow_print === true,
		leases: typeof s.leases === "number" ? s.leases : 0,
		description: typeof s.description === "string" ? s.description : undefined,
	};
};

/** The rows of a `secrets` array; `null` when the server did not send one (a hostd from before leases). */
export function parseSecrets(list: unknown): SecretRow[] | null {
	if (!Array.isArray(list)) return null;
	return dedupeBy(
		list.map(asRow).filter((r): r is SecretRow => r !== null),
		(r) => r.scope + r.name,
	);
}

/** What a crewmate sees: its own secrets, and the ones it also gets from its group. */
export interface CrewmateSecrets {
	own: SecretRow[];
	inherited: SecretRow[];
}

export function parseCrewmateSecrets(reply: unknown): CrewmateSecrets | null {
	const r = reply as { secrets?: unknown; inherited?: unknown } | null;
	const own = parseSecrets(r?.secrets);
	return own ? { own, inherited: parseSecrets(r?.inherited) ?? [] } : null;
}

/** A secret's name is an environment variable name (hostd refuses any other). */
export const isSecretName = (name: string): boolean => /^[A-Za-z_][A-Za-z0-9_]{0,127}$/.test(name);

const route = (hostKey: string): Record<string, unknown> => (hostKey ? { host: hostKey } : {});
const who = (o: SecretOwner) => ("crewmate" in o ? { crewmate: o.crewmate } : { group: o.group });

export async function crewmateSecrets(hostKey: string, id: string): Promise<CrewmateSecrets | null> {
	return parseCrewmateSecrets(await hostCall<unknown>("crewmate_secrets", { ...route(hostKey), id }));
}

export async function groupSecrets(hostKey: string, id: string): Promise<SecretRow[] | null> {
	const r = await hostCall<{ secrets?: unknown }>("group_secrets", { ...route(hostKey), id });
	return parseSecrets(r?.secrets);
}

export interface SecretPut {
	value: string;
	mode?: SecretMode;
	description?: string;
	allowPrint?: boolean;
}

export const setSecret = (hostKey: string, o: SecretOwner, key: string, p: SecretPut) =>
	hostCall("crewmate" in o ? "crewmate_secret_set" : "group_secret_set", {
		...route(hostKey),
		id: "crewmate" in o ? o.crewmate : o.group,
		key,
		value: p.value,
		...(p.mode ? { mode: p.mode } : {}),
		...(p.description !== undefined ? { description: p.description } : {}),
		...(p.allowPrint !== undefined ? { allow_print: p.allowPrint } : {}),
	});

/** A group's secret is deleted (`group_secret_delete`); a crewmate's own is revoked, there is no delete for it. */
export const deleteGroupSecret = (hostKey: string, group: string, key: string) =>
	hostCall("group_secret_delete", { ...route(hostKey), id: group, key });

export const revokeSecret = (hostKey: string, o: SecretOwner, name: string) =>
	hostCall("crew_secret_revoke", { ...route(hostKey), ...who(o), name });

export const restoreSecret = (hostKey: string, o: SecretOwner, name: string) =>
	hostCall("crew_secret_restore", { ...route(hostKey), ...who(o), name });

export const setSecretMode = (hostKey: string, o: SecretOwner, name: string, mode: SecretMode) =>
	hostCall("crew_secret_mode_set", { ...route(hostKey), ...who(o), name, mode });

/** Move every secret of the owner (the migration of the ones set before leases). */
export const moveAllSecrets = (hostKey: string, o: SecretOwner, mode: SecretMode) =>
	hostCall<{ moved?: string[] }>("crew_secret_mode_set", {
		...route(hostKey),
		...who(o),
		name: "",
		mode,
		all: true,
	});

/** The secrets of `rows` that are in the agent's environment and not revoked: what the banner offers to move. */
export const envRows = (rows: readonly SecretRow[]): SecretRow[] =>
	rows.filter((r) => r.mode === "env" && !r.revoked);
