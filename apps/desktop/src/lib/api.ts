import { invoke } from "@tauri-apps/api/core";
import { coded } from "#lib/hostText.ts";
import type { Found } from "#lib/components/sidebar/discovery.ts";
import type { Identity } from "#lib/shell/identity.ts";
import type { ProviderState } from "#lib/commitMessage.ts";
import type { HygieneFixed, HygieneReport } from "#lib/settings/hygiene.ts";
import { parseBranches, parseSwitched, type Branches, type Switched } from "#lib/branches.ts";

/** What a file panel is asked for. */
export interface PathDialog {
	title?: string;
	/** A folder, not a file (open panel only). */
	directory?: boolean;
	/** Where to start; a file path also names the file to save as. */
	defaultPath?: string;
	filters?: { name: string; extensions: string[] }[];
}

export interface DiscoverArgs {
	/** Extra folders besides the defaults (absolute or `~/…`). */
	roots?: string[];
	/** Scan only `roots`. */
	only_roots?: boolean;
	/** Also report git roots without atlas.yaml. */
	candidates?: boolean;
	depth?: number;
}

export interface DiscoverDone {
	roots: string[];
	dirs: number;
	unreadable: number;
	elapsed_ms: number;
	cancelled: boolean;
}

export interface TidyItem {
	id: string;
	root: string;
	branch?: string;
	parent?: string;
	why?: "volume" | "denied" | "repository" | "locked" | "project" | "worktrees";
}

export interface TidyReport {
	removed: TidyItem[];
	moved: TidyItem[];
	added: TidyItem[];
	kept: TidyItem[];
	batch?: number;
}

export interface ProjectView {
	id: string;
	root: string;
	name: string;
	pinned: boolean;
	/** Its place in the person's own order; none until they moved a project. */
	order?: number | null;
	running: boolean;
	mode: string | null;
	services_total: number;
	services_healthy: number;
	error: string | null;
	profiles: string[];
	/** Linked worktree: id of the main checkout. */
	parent: string | null;
	port_offset: number;
	branch: string | null;
	/** `ssh:<alias>` for checkouts on an SSH host. */
	host: string | null;
	/** The id of the computer it is on; absent means this one. */
	computer?: string;
	/** The repository's one name (`github.com/owner/repo`), `origin`'s first; compared as is, never made here. */
	key?: string | null;
	/** The keys of every remote, `key` first. */
	keys?: string[];
	/** User-chosen icon and color; null = automatic. */
	identity: Identity | null;
	/** The checkout's folder is gone from this machine (null = present, or an SSH project). */
	missing: "root" | "unreadable" | null;
	/**
	 * `file`: an atlas.yaml is on disk. `detected`: Atlas detected the stack in memory (offer "Save as atlas.yaml").
	 * `none`: a plain folder, which has no config to talk about.
	 */
	config_source: "file" | "detected" | "none";
	/**
	 * `folder`: a plain folder (no git, atlas.yaml or manifest, not promoted): explorer and editor only, no services,
	 * no atlas.yaml prompt, no Changes or PR. `project`: everything else.
	 */
	kind: "project" | "folder";
	/** `origin` URL last seen while the project existed (set when missing). */
	last_remote: string | null;
}

/** Why a directory was not seeded: serialized `atlas_core::seed::Skip` (`detail` only for `failed`). */
export interface SeedSkip {
	reason: "missing" | "exists" | "invalid" | "not_relocatable" | "unsupported" | "failed" | "unknown_layout";
	detail?: string;
}

export interface SeedReport {
	seeded: string[];
	skipped: [string, SeedSkip][];
	/** Wall time of the clone step, ms. */
	ms: number;
}

export interface WorktreeProgress {
	creation_id: string;
	step: "fetch" | "add" | "shared" | "seed" | "done" | "error";
	message?: string;
	worktree?: {
		id: string;
		path: string;
		branch: string;
		base: string;
		portOffset: number;
		repoId: string;
		name: string;
		linkedPr: number | null;
	};
	setup?: { argv: string[]; env: Record<string, string> } | null;
	/** Copy-on-write clone of the main checkout's heavy dirs (`atlas_core::seed::Report`); null when there was nothing to seed or the checkout is on an SSH host. */
	seed?: SeedReport | null;
}

export interface WorktreeRisk {
	kept: "locked" | "dirty" | "secrets" | "unpushed" | null;
	owner?: string;
}

export interface WorktreeStats {
	kb: number | null;
	dirty: boolean | null;
	ahead: number | null;
	behind: number | null;
	base: string | null;
	last_commit: number | null;
}

export type ServiceKind = "web" | "api" | "database" | "cache" | "worker" | "task";

export interface ServiceDef {
	name: string;
	port: number | null;
	/** Named address (`web.shop.localhost`) and the URL to open it; same values as `atlas_config`. */
	hostname?: string | null;
	url?: string | null;
	enabled: boolean;
	kind: ServiceKind;
	/** `open_key` from atlas.yaml: a bare key that opens the service (same as the TUI). */
	open_key: string | null;
	/** Browser URL for web/api, connection URL (copied) for database/cache. */
	target: { how: "browser" | "copy"; url: string } | null;
	/** The config says it answers HTTP (`health`, `open_url`, `ready.http`, `open_key`): offered first. */
	http?: boolean;
	command: string | null;
	dir: string | null;
	/** Services this one waits for, in declaration order. */
	depends_on: string[];
}

interface ActionDef {
	key: string;
	label: string;
	group: string | null;
	confirm: string | null;
	session: boolean;
}

/** Dependency-install step (`pre_command` or the auto-detected installer). */
export interface SetupConfig {
	/** Effective command; null when there is nothing to run. */
	command: string | null;
	/** `always`: every start; `lockfile`: only when node_modules is missing/stale. */
	when: "always" | "lockfile";
	/** No `pre_command` in atlas.yaml: the installer was auto-detected. */
	auto: boolean;
}

/** `.logs/setup.json`: state of the last run. */
interface SetupRun {
	state: "running" | "ok" | "failed";
	command: string;
	started_at: number;
	finished_at?: number;
	reason?: string;
}

export interface SetupStatus {
	status: SetupRun | null;
	/** Last 200 lines of `.logs/setup.log`. */
	output: string;
}

/** What the Add flow learns about a picked folder (`project_probe`). */
export interface Probe {
	picked: string;
	/** Where `atlas.yaml` is (the picked folder or one above it); the picked folder when there is none. */
	root: string;
	has_config: boolean;
	name: string;
	/** Id of the project already registered for this folder. */
	registered: string | null;
}

/** Where opening a path leads (`path_locate`). */
export interface OpenPlan {
	/** A file of no project and no added folder: opens in the light editor and registers nothing. */
	standalone: boolean;
	/** The folder to open; for a standalone file, the folder it sits in. */
	root: string;
}

/** What `atlas init` would write in a folder (`project_init_preview`). */
export interface InitPreview {
	yaml: string;
	detected: string | null;
	services: string[];
}

export interface ProjectConfig {
	name: string;
	services: ServiceDef[];
	actions: ActionDef[];
	setup: SetupConfig;
	/** What Atlas recognised in a folder without atlas.yaml (`Rust project (Cargo.toml)`); null with a file or when nothing was. */
	detected: string | null;
}

export interface Problem {
	path: string;
	message: string;
}

type ServiceCmd = "start_service" | "stop_service" | "restart_service";

export interface ShellInfo {
	configured: string | null;
	installed: string[];
	probe: {
		shell: string;
		source: "settings" | "account" | "$SHELL" | "default";
		flags: string | null;
		error: string | null;
		took_ms: number;
	} | null;
	path: string[];
	tools: [string, string | null][];
}

export const api = {
	list: () => invoke<ProjectView[]>("projects_list"),
	add: (root: string) => invoke<ProjectView>("projects_add", { root }),
	resync: (id: string) => invoke<void>("live_resync", { id }),
	remove: (id: string) => invoke<void>("projects_remove", { id }),
	pin: (id: string, pinned: boolean) => invoke<void>("projects_pin", { id, pinned }),
	/** The person's own order of the projects: the pinned ones, then the others. */
	arrange: (pinned: string[], others: string[]) => invoke<void>("projects_arrange", { pinned, others }),
	/** `null` (or an empty identity) goes back to the automatic icon and color. */
	setIdentity: (id: string, identity: Identity | null) =>
		invoke<void>("projects_set_identity", { id, identity }),
	discover: (args: DiscoverArgs = {}) => invoke<DiscoverDone>("projects_discover", { args }),
	discoverCancel: () => invoke<void>("projects_discover_cancel"),
	relink: (id: string, root: string) => invoke<ProjectView>("projects_relink", { id, root }),
	/** Keep the list true to git and the disk; `apply: false` only says what would change. */
	tidy: (args: { apply: boolean; auto?: boolean; projects?: boolean }) =>
		invoke<TidyReport>("projects_tidy", args),
	tidyUndo: (batch?: number) => invoke<TidyReport>("projects_tidy_undo", { batch }),
	findMoved: (id: string) => invoke<Found | null>("projects_find_moved", { id }),
	/** "Use as project": a plain folder gets the full project UI from now on (nothing is written to the folder). */
	promote: (id: string) => invoke<void>("project_promote", { id }),
	/** How opening `path` goes: a project or folder to open, or a standalone file (no project is registered). */
	locate: (path: string) => invoke<OpenPlan>("path_locate", { path }),
	initProject: (dir: string) => invoke<ProjectView>("project_init", { dir }),
	/** Write the detected config as atlas.yaml (exactly what the header shows) and reload the project as file-backed. */
	saveConfig: (id: string) => invoke<ProjectView>("project_save_config", { id }),
	probe: (dir: string) => invoke<Probe>("project_probe", { dir }),
	initPreview: (dir: string) => invoke<InitPreview>("project_init_preview", { dir }),
	start: (id: string, profiles: string[] = [], services: string[] = []) =>
		invoke<void>("stack_start", { id, services, profiles }),
	stop: (id: string) => invoke<void>("stack_stop", { id }),
	service: (id: string, cmd: ServiceCmd, service: string) =>
		invoke<unknown>("service_cmd", { id, cmd, service }),
	action: (id: string, target: string, confirmed: boolean) =>
		invoke<{ needs_confirm?: string; label?: string; action?: string }>("action_run", {
			id,
			target,
			confirmed,
		}),
	projectConfig: (id: string) => invoke<ProjectConfig>("project_config", { id }),
	setupStatus: (id: string) => invoke<SetupStatus>("setup_status", { id }),
	setupRun: (id: string) => invoke<{ ok: boolean; reason?: string; skipped?: boolean }>("setup_run", { id }),
	configRead: (id: string) => invoke<{ text: string; path: string }>("config_read", { id }),
	configSchema: () => invoke<string>("config_schema"),
	configValidate: (id: string, text: string) => invoke<Problem[]>("config_validate", { id, text }),
	configWrite: (id: string, text: string) => invoke<void>("config_write", { id, text }),
	openEditor: (id: string) => invoke<void>("open_in_editor", { id }),
	openUrl: (url: string) => invoke<void>("open_url", { url }),
	reveal: (id: string) => invoke<void>("reveal", { id }),
	revealPath: (path: string) => invoke<void>("reveal_path", { path }),
	/** The OS open panel for one file or folder (`null` = cancelled). Rust asks the native-UI gate first: an agent instance never shows it. */
	pickPath: (options: PathDialog = {}) => invoke<string | null>("pick_path", { options }),
	/** The OS save panel (`null` = cancelled). */
	savePath: (options: PathDialog = {}) => invoke<string | null>("save_path", { options }),
	/** The OS save panel, then `data` (base64) written there: the path (`null` = cancelled). */
	saveFile: (options: PathDialog, data: string) => invoke<string | null>("save_file", { options, data }),
	shellInfo: () => invoke<ShellInfo>("shell_info"),
	shellSet: (shell: string | null) => invoke<ShellInfo>("shell_set", { shell }),
	settings: () => invoke<Record<string, unknown>>("settings_get"),
	settingsPatch: (patch: Record<string, unknown>) =>
		invoke<Record<string, unknown>>("settings_patch", { patch }),
	worktreeCreate: (args: {
		repoId: string;
		name?: string;
		base?: string;
		branch?: string;
		runSetup?: boolean;
		pr?: number;
	}) => invoke<{ creation_id: string }>("worktree_create", { args }),
	/** Rejects with a `HostError` (code `worktree.locked`) when somebody else holds the worktree's lock. */
	worktreeRemove: (id: string, force: boolean) =>
		invoke<{ preserved_branch: string | null }>("worktree_remove", { id, force }).catch(coded),
	/** What deleting worktree `id` would destroy, or who else holds it. */
	worktreeRisk: (id: string) => invoke<WorktreeRisk>("worktree_risk", { id }),
	gitRefs: (id: string) => invoke<string[]>("git_refs", { id }),
	worktreesImport: (repoId: string) => invoke<number>("worktrees_import", { repoId }),
	worktreeStats: (id: string) => invoke<WorktreeStats>("worktree_stats", { id }),
	/** Orphaned tagged processes and disk per project; changes nothing. */
	hygieneReport: () => invoke<HygieneReport>("hygiene_report"),
	/** End the orphans and free what Atlas owns (never `target/`, `node_modules` or worktrees). */
	hygieneFix: () => invoke<{ fixed: HygieneFixed; report: HygieneReport }>("hygiene_fix"),
	/** `merged`: Rust checks with `gh` that the branch's PR is merged before removing anything. */
	worktreeAutoRemove: (id: string, merged: boolean) =>
		invoke<
			| { kept: "not_merged" | "dirty" | "secrets" | "unpushed" }
			| { kept: "locked"; reason: string; owner?: string }
			| { removed: true; branch: string | null }
		>("worktree_auto_remove", { id, merged }),
};

/** The words of a rejection: a command's own text, an `Error`, or a coded one (`{code, args, message}`) nobody worded. */
export function errText(e: unknown): string {
	if (typeof e === "string") return e;
	const message = (e as { message?: unknown } | null | undefined)?.message;
	return typeof message === "string" ? message : JSON.stringify(e);
}

interface DiffLine {
	kind: "ctx" | "add" | "del";
	text: string;
	old_no?: number;
	new_no?: number;
}
export interface DiffHunk {
	header: string;
	old_start: number;
	old_lines: number;
	new_start: number;
	new_lines: number;
	lines: DiffLine[];
}
export interface FileDiff {
	path: string;
	old_path?: string;
	status: "modified" | "added" | "deleted" | "renamed" | "untracked" | "typechange" | "conflict";
	staged: boolean;
	binary: boolean;
	hunks: DiffHunk[];
}
export interface GitEntry {
	path: string;
	orig?: string;
	x: string;
	y: string;
	conflict?: boolean;
}
export interface GitStatus {
	branch: string | null;
	upstream: string | null;
	ab: string | null;
	base: string;
	vs_base: { ahead: number; behind: number } | null;
	entries: GitEntry[];
	operation: "merge" | "rebase" | null;
}
interface RunResult {
	code: number | null;
	stdout: string;
	stderr: string;
}

export const git = {
	diff: (id: string, mode: "working" | "staged" | "base", base?: string) =>
		invoke<{ files: FileDiff[]; base: string | null }>("git_diff", { id, mode, base: base ?? null }),
	status: (id: string) => invoke<GitStatus>("git_status", { id }),
	run: (id: string, args: string[], stdin?: string) =>
		invoke<RunResult>("git_run", { id, args, stdin: stdin ?? null }),
	/** Name and email of the GitHub account `gh` is signed in as (through the worktree's host); null when there is none. */
	ghIdentity: (id: string) => invoke<{ name: string; email: string } | null>("gh_identity", { id }),
	files: (id: string) => invoke<string[]>("git_files", { id }),
	commitMsgProvider: () => invoke<ProviderState>("commit_msg_provider"),
	/** Starts a run; progress arrives as `commit-msg://<request>` events. Rejects with `no_provider` when none is set up. */
	commitMsgGenerate: (id: string, instruction?: string) =>
		invoke<string>("commit_msg_generate", { id, instruction: instruction ?? null }),
	commitMsgCancel: (request: string) => invoke<void>("commit_msg_cancel", { request }),
	branches: async (id: string): Promise<Branches> => parseBranches(await invoke("git_branches", { id })),
	/** `create`: new branch from HEAD; `stash`: stash (incl. untracked) first. */
	switch: async (
		id: string,
		branch: string,
		opts: { create?: boolean; stash?: boolean } = {},
	): Promise<Switched> =>
		parseSwitched(
			await invoke("git_switch", { id, req: { branch, create: !!opts.create, stash: !!opts.stash } }),
		),
};
