/**
 * The owner's "Invite someone" dialog (`InviteDialog.svelte`): the choices, the call (`invite_create`) and what came
 * back. One form per dialog, never kept after it closes: the token is shown once and hostd keeps only its hash.
 */
import { dedupeBy } from "#lib/dedupe.ts";
import { hostCall } from "#lib/host.ts";
import { messageOf } from "#lib/errors/report.ts";
import { DEFAULT_EXPIRY, type Created, type InviteRole, inviteMessage } from "#lib/crew/invite/invite.ts";

/** One row of `member_list.roles`: what a role can and cannot do, as hostd's table says. */
export interface RoleRow {
	role: string;
	can: string[];
	cannot: string[];
}

export type Phase = "form" | "creating" | "done" | "failed";

export class InviteForm {
	role = $state<InviteRole>("operator");
	/** The group they will see and nothing else; `""`: the whole server. */
	project = $state("");
	/** Whether the server can keep a person to a project (`project_members`): `undefined` until it said. */
	perProject = $state<boolean | undefined>(undefined);
	name = $state("");
	note = $state("");
	expiry = $state(DEFAULT_EXPIRY);
	phase = $state<Phase>("form");
	created = $state<Created | null>(null);
	/** The role table of the server (`member_list.roles`): what each choice allows, in the hint under it. */
	roles = $state<RoleRow[]>([]);
	/** Unix ms the reply came: the short code's ten minutes count from here. */
	madeAt = $state(0);
	renewing = $state(false);
	/** Why it failed, in the app's language (a coded rejection is already worded; anything else is hostd's own text). */
	error = $state("");

	/**
	 * `server`: the routing key of the crew server (what `hostCall` takes as `host`). `serverName` words the message the
	 * owner copies; `onCreated` lets the list behind the dialog read again.
	 */
	constructor(
		private readonly server: () => string,
		private readonly serverName: () => string,
		private readonly onCreated?: (c: Created) => void,
	) {}

	readonly busy = $derived(this.phase === "creating");

	/** The message the owner copies: a getter, since a field initializer runs before the constructor's parameters exist. */
	get message(): string {
		return this.created ? inviteMessage(this.created, this.serverName()) : "";
	}

	/** Whether this server can keep a person to one project, once per opening. One that does not answer cannot. */
	loadCaps = async () => {
		const info = await hostCall<{ caps?: unknown }>("info", { host: this.server() }).catch(() => null);
		this.perProject = Array.isArray(info?.caps) && info.caps.includes("project_members");
		// Never sent as an invite to the whole server: the choice goes back to what is on screen.
		if (!this.perProject) this.project = "";
	};

	/** Read what each role may do, once per opening: the hint under the role choice is that table, not a text of ours. */
	loadRoles = async () => {
		try {
			const r = await hostCall<{ roles: RoleRow[] }>("member_list", { host: this.server() });
			this.roles = dedupeBy(r.roles, (x) => x.role);
		} catch {
			// The hint is a courtesy: creating the invite does not need it, and the invite's own reply carries the table.
			this.roles = [];
		}
	};

	create = async () => {
		if (this.phase === "creating") return;
		this.phase = "creating";
		this.error = "";
		try {
			const name = this.name.trim();
			const note = this.note.trim();
			const c = await hostCall<Created>("invite_create", {
				host: this.server(),
				// One of the two, never both: a server that cannot keep a person to a project refuses the second.
				...(this.project ? { projects: [{ group: this.project, role: this.role }] } : { role: this.role }),
				expires_in_s: this.expiry,
				...(name ? { name } : {}),
				...(note ? { note } : {}),
			});
			this.created = c;
			this.madeAt = Date.now();
			this.phase = "done";
			this.onCreated?.(c);
		} catch (e) {
			this.error = messageOf(e);
			this.phase = "failed";
		}
	};

	/** A new short code for the invite on screen. It takes a new secret, so the link made before stops working. */
	renew = async () => {
		const id = this.created?.invite.id;
		if (!id || this.renewing) return;
		this.renewing = true;
		this.error = "";
		try {
			this.created = await hostCall<Created>("invite_renew", { host: this.server(), id });
			this.madeAt = Date.now();
		} catch (e) {
			this.error = messageOf(e);
		} finally {
			this.renewing = false;
		}
	};

	/** Back to the choices, as they were: "Invite someone else", or "Try again" after a failure. */
	again = () => {
		this.created = null;
		this.error = "";
		this.phase = "form";
		this.name = "";
		this.note = "";
	};
}
