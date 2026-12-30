/** What the desktop shell says of computers (`computers_list` and its neighbours). Times are milliseconds. */

export type Os = "macos" | "linux" | "windows";

export type Link = "live" | "connecting" | "away" | "update_needed";

export interface Computer {
	/** The iroh node key; stable. */
	id: string;
	name: string;
	/** The one the person is at. */
	here: boolean;
	os: Os;
	link: Link;
	/** How, only when live. */
	route?: "direct" | "relay" | "ssh";
	/** Away since. */
	since?: number;
	/** A code of the catalog (`computer.*`), only when something is wrong. */
	why?: string;
	/** Agents working there now. */
	agents: number;
	/** Agent ids installed there; whether they are signed in is not known. */
	engines: string[];
	atlas: string;
	/** The SSH destination it was added by: a saved SSH host that became a computer is not listed twice. */
	ssh?: string;
}

/** Who may enter this computer. */
export interface Access {
	id: string;
	name: string;
	since: number;
	last_seen: number;
}

export interface Share {
	/** The long link. */
	code: string;
	/** Absent from an older host, or when it has nowhere to publish it. */
	short_code?: string;
	expires_at: number;
}

export interface Folder {
	path: string;
	git: boolean;
	name: string;
}

export type AddStep = "reach" | "install" | "start" | "pair";

export interface AddProgress {
	target: string;
	step: AddStep;
	done: boolean;
	/** The end of this computer's id: the other screen shows it beside its question. */
	tail?: string;
}

export interface AccessRequest {
	request: string;
	name: string;
	os: Os;
	/** The end of the asking computer's id, to compare with what its screen shows. */
	tail?: string;
}
