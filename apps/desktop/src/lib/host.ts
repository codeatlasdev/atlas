import { invoke } from "@tauri-apps/api/core";
import { crumbs } from "#lib/errors/breadcrumbs.ts";
import { errors } from "#lib/errors/errors.svelte.ts";
import { messageOf } from "#lib/errors/report.ts";
import { coded, isHostFailure } from "#lib/hostText.ts";

/** `host_call` with a coded rejection turned into a `HostError` (in the app's language); no outage toast. */
export const invokeHost = <T = unknown>(cmd: string, args: Record<string, unknown> = {}) =>
	invoke<T>("host_call", { cmd, args }).catch(coded);
/** Raw passthrough to `atlas hostd` (see crates/atlas-host/src/protocol.rs). */
/** hostd's `pty_running` (`crates/atlas-host/src/close.rs`). `known: false`: something could not be read. */
export interface PtyRunning {
	loses: boolean;
	known: boolean;
	name: string | null;
	busy: boolean;
	helpers: number;
	commands: string[];
	command_count?: number;
}

export const hostCall = <T = unknown>(cmd: string, args: Record<string, unknown> = {}) => {
	// Command name only: arguments can hold file contents and paths.
	if (!/^(fs_read|pty_write)/.test(cmd)) crumbs.add(`host ${cmd}`);
	return invokeHost<T>(cmd, args).catch((err) => {
		crumbs.add(`host ${cmd} failed`);
		// An outage joins the one shared toast (with its Restart / Report actions); the caller still gets
		// the rejection. Ordinary errors (a missing file) stay the caller's. A coded rejection is rendered in
		// the app's language by `invokeHost` and recognized by its code, so the language never decides what an
		// outage is.
		const m = messageOf(err);
		if (isHostFailure(err, m)) errors.captureHost(m);
		throw err;
	});
};

/** Tail of each pty's write queue: every `invoke` runs on its own task, so unchained writes can swap. */
const writes = new Map<string, Promise<unknown>>();

function queued<T>(pty: string, send: () => Promise<T>): Promise<T> {
	const run = (writes.get(pty) ?? Promise.resolve()).then(send, send);
	const tail = run.catch(() => {});
	writes.set(pty, tail);
	void tail.then(() => writes.get(pty) === tail && writes.delete(pty));
	return run;
}

interface PtyScope {
	worktree_id?: string;
	tab_id?: string;
	pane_key?: string;
}

export interface PtySummary {
	pty: string;
	cwd: string;
	argv: string[];
	scope: PtyScope;
	title: string;
	created_at: number;
	exited: { code: number | null; by?: string; signal?: string } | null;
	pid: number | null;
	/** The terminal host restarted with input for it still waiting: that may not have reached the program. */
	input_lost?: boolean;
	/** Its program runs in a login macOS ended: no window, SSH or signing from it until it is opened again. */
	login_over?: boolean;
	/** Lost to a reboot or a crash and not acted on (hostd's `term_return`); `restored` once a new shell runs. */
	returned?: {
		at_ms: number;
		cwd: string;
		restored: boolean;
		command: { kind: "resume" | "typed" | "none"; argv: string[]; line: string };
	};
	/** The host that runs it (`host_pty_list` adds it: "local", or a crew server's key). */
	host?: string;
}

interface ExecResult {
	code: number | null;
	stdout: string;
	stderr: string;
	timed_out: boolean;
}

export interface FsEntry {
	name: string;
	kind: "file" | "dir" | "symlink";
	size: number;
	mtime: number;
}

import { b64decode, b64encode } from "#lib/b64.ts";
export { b64bytes, b64decode, b64encode } from "#lib/b64.ts";

export const host = {
	ptyCreate: (a: {
		cwd: string;
		argv?: string[];
		env?: Record<string, string>;
		cols?: number;
		rows?: number;
		scope?: PtyScope;
		title?: string;
		/** `pipe`: stdin/stdout line protocol instead of a terminal. */
		mode?: "pty" | "pipe";
	}) => hostCall<{ pty: string }>("pty_create", a),
	/** `output: false`: title/exit events only (the GPU terminal reads a raw stream). */
	ptyAttach: (pty: string, replay = true, output = true) =>
		hostCall<{ cols: number; rows: number; title: string; exited: { code: number | null } | null }>(
			"pty_attach",
			{ pty, replay, output },
		),
	ptyDetach: (pty: string) => hostCall("pty_detach", { pty }),
	ptyWrite: (pty: string, text: string | Uint8Array) =>
		queued(pty, () => hostCall("pty_write", { pty, data: b64encode(text) })),
	ptyResize: (pty: string, cols: number, rows: number) => hostCall("pty_resize", { pty, cols, rows }),
	ptyKill: (pty: string) => hostCall("pty_kill", { pty }),
	/** A new shell where a lost terminal was: same id and screen, nothing run. */
	ptyReturn: (pty: string) => hostCall("pty_return", { pty }),
	/** Run the command a lost terminal registered, or `dismiss` the offer. */
	ptyResume: (pty: string, dismiss = false) => hostCall("pty_resume", { pty, dismiss }),
	/** End it in `holdMs`, unless `ptyRestore` comes first. */
	ptyClose: (pty: string, holdMs: number) => hostCall("pty_close", { pty, hold_ms: holdMs }),
	ptyRestore: (pty: string) => hostCall("pty_restore", { pty }),
	/** What ending the terminal would end. */
	ptyRunning: (pty: string) => hostCall<PtyRunning>("pty_running", { pty }),
	/** Terminals of every connected host (local + SSH). */
	ptyList: () => invoke<PtySummary[]>("host_pty_list").catch(coded),
	/** `fg` (the foreground program) is only in `pty_info`: `pty_list` no longer forks `ps` per session. */
	ptyInfo: (pty: string) =>
		hostCall<PtySummary & { cwd_now: string | null; fg: { pid: number; name: string } | null }>("pty_info", {
			pty,
		}),
	ptyRead: (pty: string, lines = 200) =>
		hostCall<{ text: string }>("pty_read", { pty, lines }).then((r) => r.text),
	/** Runs a command; stdout/stderr come back decoded. Throws on spawn errors only. */
	exec: async (
		cwd: string,
		argv: string[],
		opts: { stdin?: string; timeout_ms?: number; env?: Record<string, string> } = {},
	) => {
		const r = await hostCall<ExecResult>("exec", {
			cwd,
			argv,
			env: opts.env ?? {},
			stdin: opts.stdin === undefined ? null : b64encode(opts.stdin),
			timeout_ms: opts.timeout_ms ?? 60_000,
		});
		return { ...r, stdout: b64decode(r.stdout), stderr: b64decode(r.stderr) };
	},
	fsList: (path: string) => hostCall<{ entries: FsEntry[] }>("fs_list", { path }).then((r) => r.entries),
	fsRead: (path: string, max?: number) =>
		hostCall<{ data: string; truncated: boolean }>("fs_read", { path, max }),
	fsWrite: (path: string, text: string) => hostCall("fs_write", { path, data: b64encode(text) }),
	fsStat: (path: string) => hostCall<{ kind: string; size: number; mtime: number }>("fs_stat", { path }),
	fsMkdir: (path: string) => hostCall("fs_mkdir", { path }),
	fsRename: (from: string, to: string) => hostCall("fs_rename", { from, to }),
	fsRemove: (path: string, recursive = false) => hostCall("fs_remove", { path, recursive }),
	fsWatch: (path: string, id: string) => hostCall("fs_watch", { path, id }),
	fsUnwatch: (id: string) => hostCall("fs_unwatch", { id }),
	info: () =>
		hostCall<{ version: string; pid: number; uptime_s: number; ptys: number; hostname: string }>("info"),
};
