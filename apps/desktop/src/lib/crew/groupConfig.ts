/**
 * What a crew group carries for its members (#805), as the group dialog calls it: the instructions, the secrets (names
 * only: hostd has no command that returns a value) and the defaults. Loaded with the dialog, not at startup. Every
 * change reaches the lists through hostd's `group_changed` push.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";
import type { GroupDefaults } from "#lib/crew/groups.ts";

/** The kinds of GitHub author a default can name (hostd refuses any other). */
export const GROUP_AUTHORS = ["owner", "member", "collaborator", "contributor", "anyone"] as const;

/** Characters of a group's instructions (hostd refuses more). */
export const MAX_GROUP_INSTRUCTIONS = 10_000;

/** A secret's name is an environment variable name (hostd refuses any other). */
export const isSecretName = (name: string): boolean => /^[A-Za-z_][A-Za-z0-9_]{0,127}$/.test(name);

/** The names of a `group_secrets` reply. Never a value: hostd sends none. */
export function parseSecretNames(reply: unknown): string[] {
	const names = (reply as { names?: unknown } | null)?.names;
	return Array.isArray(names) ? dedupeBy(names.filter((x): x is string => typeof x === "string")) : [];
}

const route = (hostKey: string): Record<string, unknown> => (hostKey ? { host: hostKey } : {});

/** A group's instructions, `""` when it has none. */
export async function groupInstructions(hostKey: string, id: string): Promise<string> {
	const r = await hostCall<{ text?: string }>("group_instructions", { ...route(hostKey), id });
	return typeof r?.text === "string" ? r.text : "";
}

/** Replace a group's instructions (blank removes them); each member reads them from its next task. */
export const setGroupInstructions = (hostKey: string, id: string, text: string) =>
	hostCall("group_instructions_set", { ...route(hostKey), id, text });

/** The names of a group's secrets, sorted. */
export async function groupSecretNames(hostKey: string, id: string): Promise<string[]> {
	return parseSecretNames(await hostCall<unknown>("group_secrets", { ...route(hostKey), id }));
}

export const setGroupSecret = (hostKey: string, id: string, key: string, value: string) =>
	hostCall("group_secret_set", { ...route(hostKey), id, key, value });

export const deleteGroupSecret = (hostKey: string, id: string, key: string) =>
	hostCall("group_secret_delete", { ...route(hostKey), id, key });

/** Replace what a crewmate created in the group starts from; existing members keep what they have. */
export const setGroupDefaults = (hostKey: string, id: string, defaults: GroupDefaults) =>
	hostCall("group_defaults_set", { ...route(hostKey), id, defaults });
