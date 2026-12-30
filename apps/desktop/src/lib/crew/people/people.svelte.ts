/**
 * The People of one crew server: who is on it, with which role and devices, the pending invites, and the owner's and the
 * member's actions (`member_*`, `invite_*`). A server that does not answer keeps the last list it gave, marked with when
 * that was: never an empty list. Every action reads the list again, so the screen shows what hostd holds.
 */
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import type { InviteRecord } from "#lib/crew/invite/invite.ts";
import { hasInvites, listInvites, renewInvite, revokeInvite } from "#lib/crew/people/invitesWire.ts";
import { myRole, parsePeople, type People, type RoleId } from "#lib/crew/people/people.ts";
import { isUnknownCommand } from "#lib/crew/voice/status.svelte.ts";
import { m } from "#lib/i18n/m.ts";

/** What this computer last read of its own role on each server (by routing key). */
const roles = $state<Record<string, RoleId>>({});

/** The role of this computer's person on `hostKey`; `undefined` until read (nothing is limited until then: hostd decides). */
export const roleOn = (hostKey: string): RoleId | undefined => roles[hostKey];

/** Forget every role read (a test that read one must not leave it to the next file: the store is process-wide). */
export function forgetRoles(): void {
	for (const k of Object.keys(roles)) delete roles[k];
}

/**
 * Why a setting only the owner changes is off for this person on `hostKey`, or `null` when it is theirs (the owner, or a
 * role not read yet: hostd refuses what is not allowed, and says why).
 */
export function ownerOnlyReason(hostKey: string, name: string): string | null {
	const role = roles[hostKey];
	return role === undefined || role === "owner" ? null : m.crew_people_owner_only({ server: name });
}

/** Read this person's role on `hostKey` (one `member_list`). A server that cannot say leaves it unread. */
export async function readRole(hostKey: string): Promise<People | null | undefined> {
	try {
		const people = parsePeople(await hostCall("member_list", { host: hostKey }));
		if (people) roles[hostKey] = myRole(people);
		return people;
	} catch {
		// An older server, or one that does not answer: nothing is limited here; hostd refuses what is not allowed.
	}
}

export type PeopleSupport = "unknown" | "yes" | "no";

export class PeopleStore {
	people = $state<People | null>(null);
	invites = $state<InviteRecord[] | null>(null);
	/** Whether the server has the invites commands (`crew_invites`). */
	canInvite = $state(false);
	support = $state<PeopleSupport>("unknown");
	loaded = $state(false);
	/** Unix ms of the last read that worked. */
	readAt = $state<number | null>(null);
	/** Why the last read failed; cleared by the next one that works. */
	error = $state<string | null>(null);
	invitesError = $state<string | null>(null);
	/** Ids (members, devices, invites) with an action in flight. */
	busy = $state<Record<string, true>>({});

	constructor(readonly hostKey: string) {}

	/** The list is an old one: the server did not answer the last read. */
	readonly stale = $derived(this.loaded && this.error !== null && this.readAt !== null);

	#loading: Promise<void> | null = null;

	/** Read the list: a read already under way is the one every caller waits for (an effect and a poll start together). */
	load(): Promise<void> {
		return (this.#loading ??= this.#read().finally(() => (this.#loading = null)));
	}

	async #read(): Promise<void> {
		try {
			if (this.support !== "yes") {
				const info = await hostCall<{ caps?: unknown }>("info", { host: this.hostKey });
				const caps = Array.isArray(info?.caps) ? info.caps : [];
				this.canInvite = hasInvites(caps);
				this.support = caps.includes("crew_people") ? "yes" : "no";
				if (this.support === "no") {
					this.error = null;
					return;
				}
			}
			const people = parsePeople(await hostCall("member_list", { host: this.hostKey }));
			// A reply that is not a list is a failed read, never "nobody here".
			if (!people) throw new Error(m.crew_people_bad_list());
			this.people = people;
			roles[this.hostKey] = myRole(people);
			this.error = null;
			this.readAt = Date.now();
		} catch (e) {
			this.error = errText(e);
			return;
		} finally {
			this.loaded = true;
		}
		await this.loadInvites();
	}

	/** The owner's pending invites; a member has none to see (hostd refuses them, and they are not asked). */
	async loadInvites(): Promise<void> {
		if (!this.canInvite || this.people?.me !== "owner") {
			this.invites = null;
			return;
		}
		try {
			this.invites = await listInvites(this.hostKey);
			this.invitesError = null;
		} catch (e) {
			this.invitesError = errText(e);
		}
	}

	/** Run `call` as the action `key`: one at a time per key, the list read again after, the failure returned (not thrown). */
	async act(key: string, call: () => Promise<unknown>): Promise<string | null> {
		if (this.busy[key]) return null;
		this.busy[key] = true;
		let failure: string | null = null;
		try {
			await call();
		} catch (e) {
			failure = errText(e);
		} finally {
			delete this.busy[key];
		}
		await this.load();
		return failure;
	}

	setRole(id: string, role: RoleId) {
		return this.act(id, () => hostCall("member_set", { host: this.hostKey, id, role }));
	}

	/** Their role in one project, or `null` to take them out of it (the last one takes them off the server). */
	setProject(id: string, group: string, role: RoleId | null) {
		return this.act(id, () => hostCall("member_project_set", { host: this.hostKey, id, group, role }));
	}

	remove(id: string) {
		return this.act(id, () => hostCall("member_remove", { host: this.hostKey, id }));
	}

	revokeDevice(nodeId: string) {
		return this.act(nodeId, () => hostCall("member_device_revoke", { host: this.hostKey, node_id: nodeId }));
	}

	/**
	 * The member takes themselves off the server. Their devices are cut off with it, this computer's included, so the list
	 * is not read again on success (hostd would refuse it). A failure is read again: it may have happened after all.
	 */
	async leave(): Promise<string | null> {
		this.busy.leave = true;
		try {
			await hostCall("member_leave", { host: this.hostKey });
			return null;
		} catch (e) {
			void this.load();
			return errText(e);
		} finally {
			delete this.busy.leave;
		}
	}

	/** The new link of the invite, or the reason it could not be made. */
	async link(id: string): Promise<{ link: string } | { error: string }> {
		this.busy[id] = true;
		try {
			return { link: await renewInvite(this.hostKey, id) };
		} catch (e) {
			return { error: errText(e) };
		} finally {
			delete this.busy[id];
		}
	}

	/** A code for `member` to send to the server's Telegram bot (`/start <code>`, valid 10 minutes), or the reason it could not be made. */
	async telegramCode(member: string): Promise<{ code: string } | { error: string }> {
		this.busy[`tg-${member}`] = true;
		try {
			const r = await hostCall<{ code?: unknown }>("crew_telegram_link", { host: this.hostKey, member });
			if (typeof r?.code !== "string" || r.code === "") throw new Error(m.crew_people_bad_list());
			return { code: r.code };
		} catch (e) {
			return { error: isUnknownCommand(e, "crew_telegram_link") ? m.crew_people_telegram_old() : errText(e) };
		} finally {
			delete this.busy[`tg-${member}`];
		}
	}

	revokePending(id: string) {
		return this.act(id, () => revokeInvite(this.hostKey, id));
	}
}

/** One store of the people of each server for the screens that only read it (the chat names authors by it). */
const shared = $state<Record<string, PeopleStore>>({});

/**
 * The shared people of `hostKey`, or `undefined` before anything asked for them. It only reads: it is called from `$derived`
 * and templates, where making the store would make its state belong to that derived (a read finishing later is then refused as
 * `state_unsafe_mutation`, and no other screen sees it). The store is made by [`loadSharedPeople`], from an effect or a handler.
 */
export function sharedPeople(hostKey: string): PeopleStore | undefined {
	return shared[hostKey];
}

/** Make (once) and read the people of `hostKey`; call it from an effect or an event handler, never from a `$derived`. */
export function loadSharedPeople(hostKey: string): Promise<void> {
	let store = shared[hostKey];
	if (!store) {
		store = new PeopleStore(hostKey);
		shared[hostKey] = store;
	}
	return store.load();
}

/** Forget the shared stores (a test that read one must not leave it to the next file). */
export function forgetSharedPeople(): void {
	for (const k of Object.keys(shared)) delete shared[k];
}
