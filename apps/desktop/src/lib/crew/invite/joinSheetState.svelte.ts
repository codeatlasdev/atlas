/**
 * The invitee's join sheet (#1313): the state of one invite from the moment a link arrives to the first screen after
 * joining. The server decides everything (the role, what it may do, whether the invite is still good); this keeps what
 * the person typed and says, in words, what happened when it is not a join. Mounted once in the app layout
 * (`JoinSheet.svelte`); `show(link)` is what a launch with `atlas://crew/join?...`, a pasted link and the connect step
 * of Add a crew server all call.
 */
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { dedupeBy } from "#lib/dedupe.ts";
import { invoke } from "@tauri-apps/api/core";
import { crew } from "#lib/stores/crew.svelte.ts";
import { parseJoinError, type JoinError } from "#lib/crew/join/join.ts";
import { endedOf, isAlready, type Ended, type Joined, type Preview } from "#lib/crew/invite/invite.ts";
import { joinGate } from "#lib/crew/invite/joinGate.svelte.ts";
import { m } from "#lib/i18n/m.ts";

export type Step =
	/** Reading the invite from the server. */
	| "loading"
	/** The sheet: server, role, what it can do, the fields. */
	| "ready"
	| "joining"
	/** The server said no for good: `ended` says which. */
	| "ended"
	/** The server did not answer: the invite stays valid until it expires. */
	| "unreachable"
	/** The link or code is wrong. */
	| "invalid"
	/** The link is from a newer Atlas: update first, the join continues after. */
	| "newer"
	/** This computer is on that server already. */
	| "already"
	/** Joined: the first screen of the crew. */
	| "done"
	| "failed";

/** Kept across a restart while an update is pending: the join continues after it. */
const PENDING = "atlas.invite.pending";

export class JoinSheet {
	open = $state(false);
	step = $state<Step>("loading");
	/** What the person opened or pasted. */
	link = $state("");
	/** The server's id, when only the code was typed. */
	node = $state<string | null>(null);
	preview = $state<Preview | null>(null);
	name = $state("");
	github = $state("");
	/** Why the GitHub login was refused, next to its field. */
	githubError = $state("");
	failure = $state<JoinError | null>(null);
	joined = $state<Joined | null>(null);
	/** For `already`: the server that is here. */
	here = $state<{ key: string; name: string } | null>(null);

	readonly ended = $derived<Ended | null>(this.failure ? endedOf(this.failure.kind) : null);
	/** Why Join is off, or "". */
	readonly reason = $derived(this.name.trim() === "" ? m.crew_invite_join_reason_name() : "");
	readonly canJoin = $derived(this.step === "ready" && this.reason === "");

	/** Whoever opened the sheet from a form that is waiting for the server (Add a crew server): told when it is joined. */
	private onJoined: ((key: string) => void) | undefined;

	/** A link arrived: open the sheet on it and read what it says. */
	show = (link: string, onJoined?: (key: string) => void, node?: string) => {
		this.onJoined = onJoined;
		this.node = node?.trim() || null;
		this.link = link.trim();
		this.preview = null;
		this.joined = null;
		this.failure = null;
		this.githubError = "";
		this.github = "";
		this.name = "";
		joinGate.wanted = true;
		this.open = true;
		void this.load();
	};

	/** Read the invite (again): a retry after "can't reach" is this. */
	load = async () => {
		this.step = "loading";
		this.failure = null;
		try {
			const p = await invoke<Preview | { already: { key: string; name: string } }>("crew_invite_preview", {
				input: this.link,
				node: this.node,
			});
			if (isAlready(p)) {
				this.here = p.already;
				this.step = "already";
				return;
			}
			this.preview = { ...p, crewmates: dedupeBy(p.crewmates, (c) => c.id) };
			// The invite may carry the name the owner knows them by: it is a suggestion, they can change it.
			if (this.name.trim() === "") this.name = p.name ?? "";
			this.clearPending();
			this.step = "ready";
		} catch (e) {
			this.fail(parseJoinError(e));
		}
	};

	join = async () => {
		if (!this.canJoin) return;
		this.step = "joining";
		this.githubError = "";
		try {
			const j = await invoke<Joined>("crew_invite_join", {
				input: this.link,
				node: this.node,
				name: this.name.trim(),
				github: this.github.trim() || null,
			});
			this.joined = j;
			await crew.adoptJoined(j);
			this.step = "done";
			this.onJoined?.(j.key);
		} catch (e) {
			const err = parseJoinError(e);
			// The GitHub login is the one thing that can be fixed on the sheet itself: nothing was spent.
			if (err.kind === "invite_github") {
				this.githubError = err.detail;
				this.step = "ready";
				return;
			}
			this.fail(err);
		}
	};

	/** Open the server that is here (the invite was not needed) or the one just joined. */
	openServer = () => {
		const key = this.joined?.key ?? this.here?.key;
		this.close();
		if (!key) return;
		const first = crew.servers.find((h) => h.key === key)?.crewmates[0];
		// Its first crewmate's page, or with nobody on it the server's own page: never the screen that was there.
		if (first) void crewNav.openChat(key, first.id);
		else crewNav.openSettings({ hostKey: key });
	};

	close = () => {
		this.open = false;
		this.clearPending();
	};

	private fail(err: JoinError) {
		this.failure = err;
		switch (err.kind) {
			case "unreachable":
			case "offline":
				this.step = "unreachable";
				break;
			case "invite_newer":
				try {
					localStorage.setItem(PENDING, this.link);
				} catch {
					// Private mode: the link is still in what the person pasted.
				}
				this.step = "newer";
				break;
			case "bad_link":
			case "code_unknown":
			case "invite_invalid":
				this.step = "invalid";
				break;
			case "invite_expired":
			case "invite_used":
			case "invite_revoked":
			case "invite_locked":
				this.step = "ended";
				break;
			default:
				this.step = "failed";
		}
	}

	private clearPending() {
		try {
			localStorage.removeItem(PENDING);
		} catch {
			// Nothing was kept.
		}
	}

	/** After an update: the invite that was waiting for it opens again. */
	resume = () => {
		let link: string | null = null;
		try {
			link = localStorage.getItem(PENDING);
		} catch {
			// Nothing was kept.
		}
		if (link) this.show(link);
	};
}

export const joinSheet = new JoinSheet();
