/**
 * The pending invites of a crew server as the People screen reads them: `invite_list` and its two actions, `invite_renew`
 * (a new link for the same invite) and `invite_revoke`. Creating an invite is the invite dialog's
 * (`#lib/crew/invite/InviteDialog.svelte`); this file is the one place that knows the names of the other three.
 * The server keeps only a hash of an invite's token, so a link cannot be read back: Copy link renews the invite (same
 * id, role and expiry; the previous link stops working) and copies the new one.
 */
import { hostCall } from "#lib/host.ts";
import type { RoleId } from "#lib/crew/people/people.ts";

export interface PendingInvite {
	id: string;
	role: RoleId;
	/** The name the owner gave it (it prefills the invitee's display name). */
	name?: string;
	/** Unix seconds. */
	created_at: number;
	/** Unix seconds. */
	expires_at: number;
	/** The id of the member who made it (`owner`). */
	created_by: string;
	/** `locked`: five wrong redemptions; it cannot be redeemed, only revoked. */
	state: "pending" | "locked";
}

const isObj = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

/** The server lists `invite_list` in `info.caps` (`crew_invites`). */
export function hasInvites(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes("crew_invites");
}

/** `invite_list`'s reply, or `null` when it is not one. */
export function parseInvites(raw: unknown): PendingInvite[] | null {
	if (!isObj(raw) || !Array.isArray(raw.invites)) return null;
	return raw.invites.flatMap((i): PendingInvite[] => {
		if (!isObj(i) || typeof i.id !== "string") return [];
		if (i.role !== "operator" && i.role !== "viewer") return [];
		return [
			{
				id: i.id,
				role: i.role,
				name: typeof i.name === "string" && i.name !== "" ? i.name : undefined,
				created_at: typeof i.created_at === "number" ? i.created_at : 0,
				expires_at: typeof i.expires_at === "number" ? i.expires_at : 0,
				created_by: typeof i.created_by === "string" ? i.created_by : "owner",
				state: i.state === "locked" ? "locked" : "pending",
			},
		];
	});
}

export async function listInvites(host: string): Promise<PendingInvite[]> {
	const list = parseInvites(await hostCall("invite_list", { host }));
	if (!list) throw new Error("invite_list: not a list");
	return list;
}

/** The new link of invite `id`; the one it had stops working. */
export async function renewInvite(host: string, id: string): Promise<string> {
	const r = await hostCall<{ link?: unknown }>("invite_renew", { host, id });
	if (typeof r?.link !== "string" || r.link === "") throw new Error("invite_renew: no link");
	return r.link;
}

export async function revokeInvite(host: string, id: string): Promise<void> {
	await hostCall("invite_revoke", { host, id });
}
