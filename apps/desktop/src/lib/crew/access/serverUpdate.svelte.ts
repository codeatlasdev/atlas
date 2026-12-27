/**
 * Updating one crew server from Atlas Desktop: `atlas crew update <admin address>` streamed like the install, with the
 * stages of `updateStages.ts`, an optional pause of the crew around it, and a way back to the previous binary.
 *
 * The address is the ADMIN one the server was installed with (the account that can `sudo`), the same registry entry
 * the capture-browsers row reads and saves (`crew.servers[].admin`): there is no second place for it. The sudo password
 * is asked only when the CLI says it needs one, goes to the CLI's stdin for that call and is never kept.
 */
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { errText } from "#lib/api.ts";
import { hostCall } from "#lib/host.ts";
import { needsSudoPassword } from "#lib/crew/onboarding/installProgress.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import {
	applyUpdateLine,
	finishStages,
	initialStages,
	outcomeOf,
	startCheck,
	visibleLine,
	type Outcome,
	type StageProgress,
} from "./updateStages.ts";
import { serverVersionOf } from "./serverVersion.ts";

type InstallLineEvent = { line: string; is_err: boolean };

/** Lines of the log kept on screen. */
const LOG_LINES = 200;
/** After the CLI is done, hostd's answer is read up to this many times, this far apart (the ssh tunnel reconnects). */
const CHECK_TRIES = 15;
const CHECK_GAP_MS = 2000;

/** What the last update replaced, by server key, for the "Roll back to X" button: kept for this session only. */
export const rollbackPoints = $state<Record<string, string>>({});

/**
 * The updater of each server that ran one in this session, so leaving its page and coming back shows the same run (and
 * cannot start a second one).
 */
export const keptUpdates: Record<string, ServerUpdate> = {};

export type UpdatePhase = "idle" | "running" | "updated" | "rolledBack" | "down" | "failed";

export interface UpdateOptions {
	/** This app's version: what an update brings the server to. */
	app: () => string | null;
	/** Waits between two reads of hostd's answer; tests pass a no-op. */
	sleep?: (ms: number) => Promise<void>;
}

export class ServerUpdate {
	phase = $state<UpdatePhase>("idle");
	/** The server's version as hostd reports it; null until read, or when it cannot be. */
	version = $state<string | null>(null);
	/** The last read of the version failed or was refused (the row says "Can't read the version"). */
	versionError = $state(false);
	/** The server is at this version but runs under unit files of an older one: an update rewrites them. */
	staleUnits = $state(false);
	progress = $state<StageProgress>(initialStages(false));
	log = $state<string[]>([]);
	/** Why the run failed, as the CLI said it. */
	error = $state("");
	/** The version the run ended on (what hostd answered), for "Updated to X" / "Rolled back to Y". */
	endedOn = $state<string | null>(null);
	needsPassword = $state(false);
	password = $state("");
	/** The box "Pause the crew while updating". Starts ticked when a task is running. */
	pauseFirst = $state(false);
	startedAt = $state(0);
	/** The crew was paused by this run and is resumed when it ends (the owner's own pause is never lifted). */
	#pausedByUs = false;
	/** How the swap ended, from the CLI's `outcome:` line. */
	#outcome: Outcome | null = null;

	constructor(
		readonly hostKey: string,
		private readonly opt: UpdateOptions,
	) {}

	/** The admin address the server was installed with; absent on a server added before it was kept. */
	get admin() {
		return crew.servers.find((h) => h.key === this.hostKey)?.admin;
	}
	get running() {
		return this.phase === "running";
	}
	get canRun() {
		return !!this.admin && !this.running && crew.serverOk(this.hostKey);
	}
	/** A task is running on the server: the sheet suggests pausing, since the update puts it back in its queue. */
	get taskRunning() {
		return (
			crew.servers.find((h) => h.key === this.hostKey)?.crewmates.some((c) => c.state === "working") ?? false
		);
	}
	get previous() {
		return rollbackPoints[this.hostKey] ?? null;
	}

	/** Open the sheet fresh: nothing of an earlier run stays on screen. */
	prepare() {
		this.phase = "idle";
		this.log = [];
		this.error = "";
		this.endedOn = null;
		this.needsPassword = false;
		this.password = "";
		this.progress = initialStages(false);
		this.pauseFirst = this.taskRunning && !crew.isPaused(this.hostKey);
	}

	/** Ask hostd for its version. A server that does not answer keeps the last version read. */
	async readVersion(): Promise<string | null> {
		try {
			const v = serverVersionOf(await hostCall("info", { host: this.hostKey }));
			this.version = v;
			this.versionError = v === null;
			return v;
		} catch {
			this.versionError = true;
			return null;
		}
	}

	/** Ask over the admin address whether the unit files are behind; a server that cannot be asked says nothing. */
	async readUnits(): Promise<void> {
		const a = this.admin;
		if (!a) return;
		this.staleUnits = await invoke<boolean>("crew_server_units", {
			target: a.target,
			port: a.port && a.port !== 22 ? a.port : null,
			...(a.identity ? { identity: a.identity } : {}),
		}).then(
			(stale) => stale === true,
			() => false,
		);
	}

	private args(rollback: boolean): Record<string, unknown> {
		const a = this.admin;
		if (!a) throw new Error("no admin address");
		return {
			target: a.target,
			port: a.port && a.port !== 22 ? a.port : null,
			...(a.identity ? { identity: a.identity } : {}),
			...(rollback ? { rollback: true } : {}),
			...(this.needsPassword && this.password ? { sudoPassword: this.password } : {}),
		};
	}

	/** After the CLI succeeded: read hostd's answer until it comes (the tunnel is reconnecting after the restart). */
	private async awaitVersion(): Promise<string | null> {
		const sleep = this.opt.sleep ?? ((ms) => new Promise((r) => setTimeout(r, ms)));
		for (let i = 0; i < CHECK_TRIES; i++) {
			const v = await this.readVersion();
			if (v) return v;
			await sleep(CHECK_GAP_MS);
		}
		return null;
	}

	/** Run the update (or, with `rollback`, restore the previous binary). */
	async run(rollback = false) {
		if (!this.canRun) return;
		const before = this.version;
		keptUpdates[this.hostKey] = this;
		this.phase = "running";
		this.error = "";
		this.endedOn = null;
		this.log = [];
		this.startedAt = Date.now();
		this.#outcome = null;
		this.progress = initialStages(rollback);
		const unlisten = await listen<InstallLineEvent>("crew://install-line", (e) => {
			this.progress = applyUpdateLine(this.progress, e.payload.line);
			this.#outcome = outcomeOf([e.payload.line]) ?? this.#outcome;
			const line = visibleLine(e.payload.line);
			if (line) this.log = [...this.log, line].slice(-LOG_LINES);
		});
		try {
			if (this.pauseFirst && !this.#pausedByUs && !crew.isPaused(this.hostKey)) {
				await crew.pauseServer(this.hostKey);
				this.#pausedByUs = true;
			}
			await invoke("crew_server_update", this.args(rollback));
			this.password = "";
			this.needsPassword = false;
			this.progress = startCheck(this.progress);
			const now = await this.awaitVersion();
			this.progress = finishStages(this.progress);
			this.endedOn = now ?? (rollback ? null : this.opt.app());
			if (rollback) delete rollbackPoints[this.hostKey];
			else if (before && this.endedOn && before !== this.endedOn) rollbackPoints[this.hostKey] = before;
			this.phase = "updated";
			if (this.staleUnits) await this.readUnits();
		} catch (e) {
			this.error = errText(e);
			this.needsPassword = needsSudoPassword(this.error);
			const outcome = this.#outcome;
			this.phase = outcome === "rolled_back" ? "rolledBack" : outcome === "down" ? "down" : "failed";
			if (outcome === "rolled_back") this.endedOn = (await this.readVersion()) ?? before;
		} finally {
			unlisten();
			// A password still to come keeps the pause: the retry is the same run.
			if (this.#pausedByUs && !this.needsPassword) await this.resume();
		}
	}

	private async resume() {
		this.#pausedByUs = false;
		try {
			await crew.resumeServer(this.hostKey);
		} catch {
			// the crew stays paused: its row says so and its Resume button is on the same page
		}
	}

	/** Leave the sheet while a password is still wanted: the pause this run made is lifted. */
	async cancelPending() {
		if (this.#pausedByUs) await this.resume();
	}
}
