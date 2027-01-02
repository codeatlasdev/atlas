/**
 * A clone the person asked for, over hostd's `clone_*` commands of the place it goes to (this computer, another one or
 * an SSH host). It lives here and not in the dialog: closing the dialog never loses a running clone.
 */
import { toast } from "@codeatlasdev/ui";
import { invoke } from "@tauri-apps/api/core";
import { api, errText } from "#lib/api.ts";
import { addFolder } from "#lib/components/sidebar/projects.ts";
import { invokeHost } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { computers } from "./computers.svelte.ts";
import { cloneError } from "./cloneWords.ts";

/** Where a clone goes. This computer is `{}`. */
export interface Place {
	computer?: string;
	host?: string;
}

export interface Plan {
	url: string;
	name: string;
	parent: string;
	dest: string;
	taken: boolean;
	existing: string[];
}

export interface Repo {
	name: string;
	private: boolean;
	description: string | null;
	url: string;
}

interface Status {
	state: "running" | "done" | "failed" | "cancelled";
	phase: string;
	percent?: number;
	error?: { code: string; detail: string };
}

const POLL_MS = 250;
const RETRY_MS = 1000;
/** How long a place may not answer before its clone is given up on. */
const OUTAGE_MS = 120_000;
const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));
const PARENT_KEY = "atlas.cloneParent.";

/** The `host` argument of `host_call` for a place; `undefined`: this computer. */
export const hostOf = (p: Place) =>
	p.computer ? `computer:${p.computer}` : p.host ? `ssh:${p.host}` : undefined;

const on = (p: Place, args: Record<string, unknown>) => {
	const host = hostOf(p);
	return host ? { ...args, host } : args;
};

/** The folder chosen before for this place. */
export function rememberedParent(p: Place): string {
	try {
		return localStorage.getItem(PARENT_KEY + (hostOf(p) ?? "local")) ?? "";
	} catch {
		return "";
	}
}

function remember(p: Place, parent: string) {
	try {
		localStorage.setItem(PARENT_KEY + (hostOf(p) ?? "local"), parent);
	} catch {
		// private mode: chosen again next time
	}
}

/** Whether the hostd of the place can clone. */
export async function canClone(p: Place): Promise<boolean> {
	const info = await invokeHost<{ caps?: string[] }>("info", on(p, {}));
	return !!info?.caps?.includes("clone");
}

export const planClone = (p: Place, args: { source: string; parent?: string; name?: string }) =>
	invokeHost<Plan>("clone_plan", on(p, args));

export const listRepos = (p: Place) =>
	invokeHost<{ state: "ok" | "no_gh" | "signed_out" | "error"; repos: Repo[] }>("clone_repos", on(p, {}));

/** Make the folder at `path` of the place a project of the app, and go to it. */
export async function addCloned(p: Place, path: string): Promise<void> {
	if (p.computer) await invoke("projects_add_on", { id: p.computer, path });
	else if (p.host) await invoke("projects_add_remote", { alias: p.host, root: path });
	else return addFolder(path);
	await store.refresh();
}

class Clone {
	/** What is being typed: closing the dialog loses none of it. */
	draft = $state({ at: "0", source: "", parent: "", name: "" });
	job = $state<{
		place: Place;
		id: string;
		name: string;
		dest: string;
		phase: string;
		percent?: number;
	} | null>(null);
	/** Why the last one did not end well, until another starts. */
	failed = $state("");

	async start(p: Place, plan: Plan, source: string): Promise<void> {
		this.failed = "";
		const { job, dest } = await invokeHost<{ job: string; dest: string }>(
			"clone_start",
			on(p, { source, parent: plan.parent, name: plan.name }),
		);
		remember(p, plan.parent);
		this.job = { place: p, id: job, name: plan.name, dest, phase: "connect" };
		this.draft.source = this.draft.name = "";
		void this.#follow(p, job);
	}

	async cancel(): Promise<void> {
		const j = this.job;
		if (j) await invokeHost("clone_cancel", on(j.place, { job: j.id })).catch((e) => toast.error(errText(e)));
	}

	async #follow(p: Place, id: string) {
		let lost: number | undefined;
		for (;;) {
			const j = this.job;
			if (j?.id !== id) return;
			let s: Status;
			try {
				s = await invokeHost<Status>("clone_status", on(p, { job: id }));
				lost = undefined;
			} catch (e) {
				// A link that drops for a moment: the clone goes on there. Given up when the place says it has no such
				// clone, or has not answered for a while.
				lost ??= Date.now();
				if ((e as { code?: string }).code !== "clone.unknown_job" && Date.now() - lost < OUTAGE_MS) {
					await sleep(RETRY_MS);
					continue;
				}
				this.#end(errText(e));
				return;
			}
			if (this.job?.id !== id) return;
			if (s.state === "running") {
				j.phase = s.phase;
				j.percent = s.percent;
				await sleep(POLL_MS);
				continue;
			}
			if (s.state === "done") {
				try {
					await addCloned(p, j.dest);
				} catch (e) {
					this.#end(errText(e));
					return;
				}
				// The person may be anywhere by now: a clone that ended has no place of its own on screen.
				if (!computers.addThere) toast.success(m.clone_done({ name: j.name }));
				computers.addThere = null;
				this.job = null;
			} else this.#end(s.state === "failed" ? cloneError(s.error?.code, j.dest, s.error?.detail) : "");
			return;
		}
	}

	#end(failed: string) {
		this.failed = failed;
		this.job = null;
		if (failed && !computers.addThere) toast.error(failed);
	}
}

export const clone = new Clone();
