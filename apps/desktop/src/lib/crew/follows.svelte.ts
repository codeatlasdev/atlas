/**
 * What the person at this desktop follows on a crew server (#1315): `crewmate:<id>` and `task:<id>` whose end their own chats
 * and phones are told (`member_prefs` / `member_prefs_set {follows}`). Only a member has follows: the owner's menu offers none.
 */
import { hostCall } from "#lib/host.ts";

const route = (hostKey: string) => (hostKey ? { host: hostKey } : {});

/** The `follows` of a `member_prefs` reply; `null` for the owner (nothing to follow with) or a reply that is not one. */
export function parseFollows(r: unknown): string[] | null {
	const o = (r ?? {}) as { owner?: unknown; follows?: unknown };
	if (o.owner !== false) return null;
	return Array.isArray(o.follows) ? o.follows.filter((f): f is string => typeof f === "string") : [];
}

/** `follows` with `key` added or taken off. */
export function toggled(follows: string[], key: string): string[] {
	return follows.includes(key) ? follows.filter((f) => f !== key) : [...follows, key];
}

class Follows {
	/** Per server: `undefined` not read yet, `null` the owner, else the list. */
	#by = $state<Record<string, string[] | null>>({});

	/** Whether a menu should offer Follow: the server answered and the person is a member. */
	offered(hostKey: string): boolean {
		return Array.isArray(this.#by[hostKey]);
	}

	has(hostKey: string, key: string): boolean {
		return this.#by[hostKey]?.includes(key) ?? false;
	}

	async load(hostKey: string): Promise<void> {
		if (hostKey in this.#by) return;
		try {
			this.#by[hostKey] = parseFollows(await hostCall("member_prefs", route(hostKey)));
		} catch {
			// A server from before channels has no members to follow with.
			this.#by[hostKey] = null;
		}
	}

	async toggle(hostKey: string, key: string): Promise<void> {
		const now = this.#by[hostKey];
		if (!now) return;
		const next = toggled(now, key);
		this.#by[hostKey] = await hostCall("member_prefs_set", { ...route(hostKey), follows: next }).then(
			(r) => parseFollows(r) ?? next,
		);
	}
}

export const follows = new Follows();
