/**
 * GitHub crew integration state.
 * Each crew server logs in to GitHub itself via `gh auth login`.
 * The Mac never holds a GitHub token.
 */
import { clock } from "#lib/clock.svelte.ts";
import { hostCall } from "#lib/host.ts";
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";

/** Status of GitHub on one crew server. */
export interface ServerGithubStatus {
	installed: boolean;
	login: string | null;
	/** The slug of the server's GitHub App, when it has one. Absent on an older hostd, like `can`. */
	app?: string | null;
	/** What the connection lets crewmates do, and why not (hostd checks the crewmates' repositories). */
	can?: Record<GithubCapability, GithubAbility>;
	/** A push that changes a workflow file was refused and the connection still may not make it. */
	workflow_refused?: { by: "login" | "app"; repo: string | null };
}

export const GITHUB_CAPABILITIES = ["clone", "open_prs", "comment_prs", "ci_status"] as const;
export type GithubCapability = (typeof GITHUB_CAPABILITIES)[number];

export type GithubProblem =
	| "not_connected"
	| "scope"
	| "org_approval"
	| "sso"
	| "no_access"
	| "read_only"
	| "app_not_installed"
	| "app_permission"
	| "isolated"
	| "gh_missing"
	| "unreachable";

export interface GithubAbility {
	ok: boolean;
	why?: GithubProblem;
	/** `owner/name` of the repository the reason is about. */
	repo?: string;
	/** The GitHub page that fixes it. */
	url?: string;
}

/** Active device-flow login for one crew server. */
export interface ServerLoginFlow {
	user_code: string;
	verification_uri: string;
}

class GitHubCrewStore {
	// ── per-server status (keyed by host_key) ──────────────────────────────────
	private _statuses = $state(new Map<string, ServerGithubStatus>());
	// ── active login flows ────────────────────────────────────────────────────
	private _flows = $state(new Map<string, ServerLoginFlow>());
	private _polling = $state(new Set<string>());
	private _pollTimers = new Map<string, () => void>();
	/** Servers whose status is being read, and whose login is being started (the 30 s that installs `gh` and waits for the code). */
	private _loading = $state(new Set<string>());
	private _starting = $state(new Set<string>());
	/** Why the last status read or login of a server failed; shown on its row, cleared by the next try. */
	private _errors = $state(new Map<string, string>());

	// ── UI signals ────────────────────────────────────────────────────────────
	openIntegrations = $state(false);

	// ── derived ───────────────────────────────────────────────────────────────
	get statuses(): ReadonlyMap<string, ServerGithubStatus> {
		return this._statuses;
	}
	get flows(): ReadonlyMap<string, ServerLoginFlow> {
		return this._flows;
	}
	get errors(): ReadonlyMap<string, string> {
		return this._errors;
	}
	isPolling(hostKey: string): boolean {
		return this._polling.has(hostKey);
	}
	/** The status of `hostKey` is being read and none is known yet: rows show a skeleton, never "Not connected". */
	isLoading(hostKey: string): boolean {
		return this._loading.has(hostKey) && !this._statuses.has(hostKey);
	}
	/** Connect was clicked and the device code has not come back yet. */
	isStarting(hostKey: string): boolean {
		return this._starting.has(hostKey);
	}
	/** True when at least one crew server has a GitHub login or app. */
	get connected(): boolean {
		for (const s of this._statuses.values()) {
			if (s.login || s.app) return true;
		}
		return false;
	}

	// ── lifecycle ─────────────────────────────────────────────────────────────
	private _mark(set: "_loading" | "_starting" | "_polling", hostKey: string, on: boolean) {
		const next = new Set(this[set]);
		if (on) next.add(hostKey);
		else next.delete(hostKey);
		this[set] = next;
	}

	private _setError(hostKey: string, error: string) {
		const next = new Map(this._errors);
		if (error) next.set(hostKey, error);
		else next.delete(hostKey);
		this._errors = next;
	}

	private _dropFlow(hostKey: string) {
		const next = new Map(this._flows);
		next.delete(hostKey);
		this._flows = next;
	}

	/** Read the GitHub status of every crew server in `hostKeys` (the ones not read yet and the ones that failed). */
	loadServers(hostKeys: readonly string[]): Promise<void[]> {
		return Promise.all(
			hostKeys.filter((k) => !this._statuses.has(k) && !this._loading.has(k)).map((k) => this.loadServer(k)),
		);
	}

	async loadServer(hostKey: string): Promise<void> {
		this._mark("_loading", hostKey, true);
		try {
			const data = await hostCall<ServerGithubStatus>("crew_github_status", { host: hostKey });
			const next = new Map(this._statuses);
			next.set(hostKey, data);
			this._statuses = next;
			this._setError(hostKey, "");
		} catch (e) {
			// An unreachable crew server keeps the status it had; with none, the row says it could not check.
			this._setError(hostKey, errText(e));
		} finally {
			this._mark("_loading", hostKey, false);
		}
	}

	// ── connect ───────────────────────────────────────────────────────────────
	/** `workflows`: also ask to change workflow files. Start the device-flow login of one server. A second click while one is starting or waiting does nothing. */
	async startLogin(hostKey: string, workflows = false): Promise<void> {
		if (this._starting.has(hostKey) || this._flows.has(hostKey)) return;
		this._mark("_starting", hostKey, true);
		this._setError(hostKey, "");
		try {
			const flow = await hostCall<ServerLoginFlow>("crew_github_login_start", { host: hostKey, workflows });
			const next = new Map(this._flows);
			next.set(hostKey, flow);
			this._flows = next;
			this._startPolling(hostKey);
		} catch (e) {
			this._setError(hostKey, errText(e));
			toast.error(errText(e));
		} finally {
			this._mark("_starting", hostKey, false);
		}
	}

	private _startPolling(hostKey: string): void {
		this._stopPolling(hostKey);
		this._mark("_polling", hostKey, true);
		this._pollTimers.set(
			hostKey,
			clock.every(4000, () => void this._poll(hostKey)),
		);
	}

	private async _poll(hostKey: string): Promise<void> {
		try {
			const r = await hostCall<{ state: string; login?: string; error?: string }>("crew_github_login_poll", {
				host: hostKey,
			});
			if (r.state === "done") {
				this._stopPolling(hostKey);
				this._dropFlow(hostKey);
				await this.loadServer(hostKey);
			} else if (r.state === "error") {
				this._failLogin(hostKey, r.error ?? m.crew_workspace_github_sign_in_failed());
			}
			// "pending": keep polling
		} catch (e) {
			// A poll that cannot be answered ends the login: the code block would sit there waiting for nothing.
			this._failLogin(hostKey, errText(e));
		}
	}

	private _failLogin(hostKey: string, error: string) {
		this._stopPolling(hostKey);
		this._dropFlow(hostKey);
		this._setError(hostKey, error);
		toast.error(error);
	}

	/** Cancel: stop waiting and end the `gh auth login` the server started, so it does not stay up for a browser nobody opens. */
	stopPolling(hostKey: string): void {
		this._stopPolling(hostKey);
		this._dropFlow(hostKey);
		void hostCall("crew_github_login_cancel", { host: hostKey }).catch(() => {});
	}

	private _stopPolling(hostKey: string): void {
		const stop = this._pollTimers.get(hostKey);
		if (stop) {
			stop();
			this._pollTimers.delete(hostKey);
		}
		this._mark("_polling", hostKey, false);
	}

	// ── disconnect ────────────────────────────────────────────────────────────
	/** Sign the server out of GitHub; true when it did (a failure is a toast and the account stays shown). */
	async logout(hostKey: string): Promise<boolean> {
		try {
			await hostCall("crew_github_logout", { host: hostKey });
			// An app may still be there: only the server knows what is left.
			await this.loadServer(hostKey);
			return true;
		} catch (e) {
			toast.error(errText(e));
			return false;
		}
	}
}

export const githubCrew = new GitHubCrewStore();
