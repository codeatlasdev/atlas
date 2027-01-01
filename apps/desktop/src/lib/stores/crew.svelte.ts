/**
 * Atlas Crew store: crew servers, each server's crewmates, the selected crewmate, its tasks and event-driven refresh.
 *
 * Every hostd crewmate/crew command routes through `hostCall` with the server's host key in args; the local
 * daemon (key `""`) takes no host arg.
 */
import { crewWaiting, keepCrewAny } from "#lib/stores/crewWaiting.svelte.ts";
import type { AnsweredApproval } from "#lib/crew/chat/chat.svelte.ts";
import type { CrewNotice } from "#lib/crew/notify.ts";
import { shouldNotify } from "#lib/termNotice.ts";
import { crewSounds } from "#lib/crew/sound.svelte.ts";
import { hasStartGate } from "#lib/crew/startGate.ts";
import { hasCapabilities } from "#lib/crew/capabilities.ts";
import { parseAttention, parseAttentionPush, type AttentionEntry } from "#lib/crew/attention.ts";
import type { Turn, ToolItem } from "#lib/chat/model.ts";
import type { Folded } from "#lib/crew/run/fold.ts";
import { currentCall, hasRunEvents } from "#lib/crew/run/turn.ts";
import { hasStream, parseTextSince, resumePoint } from "#lib/crew/streamText.ts";
import { hasRecruitTurn } from "#lib/crew/recruit/recruitTurn.ts";
import { hasTriggerRun } from "#lib/crew/settings/triggers.ts";
import { hasSync, mergeRows, mergeTasks, parseSync } from "#lib/crew/syncMerge.ts";
import { toast } from "@codeatlasdev/ui";
import { SvelteMap } from "svelte/reactivity";
import { m } from "#lib/i18n/m.ts";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { CrewmateLook } from "#lib/crew/look.ts";
import type { UnreadMark } from "#lib/crew/crewLogic.ts";
import { hostCall } from "#lib/host.ts";
import { withCommandId } from "#lib/crew/commandId.ts";
import { parseAudit, type AuditEntry } from "#lib/crew/settings/audit.ts";
import type { ChainChange } from "#lib/crew/settings/auditChain.ts";
import { errText } from "#lib/api.ts";
import { normalizeTask, parseTasks, withParkedTask, withSettledTask } from "#lib/crew/wire.ts";
import { toSent, type PendingImage } from "#lib/crew/attachments.ts";
import { anyPaused, parseCrewList, pausedFromEvent } from "#lib/crew/pause.ts";
import {
	GROUP_STATUS_COMMAND,
	GroupsReader,
	groupActions,
	type CrewGroup,
	type GroupAction,
} from "#lib/crew/groups.ts";
import { crewmateKey } from "#lib/crew/crewmateKey.ts";
import { crewLife } from "#lib/crew/life.svelte.ts";
import {
	parseTeamPolicy,
	type DelegationDirection,
	type OrgChange,
	type TeamPolicyView,
} from "#lib/crew/org.ts";
import {
	STATUS_COMMAND,
	hasStatusCap,
	statusActions,
	statusOf,
	type StatusAction,
} from "#lib/crew/status.ts";
import {
	DEFAULT_POLICY,
	approveArgs,
	hasApprovalRecordsCap,
	parsePolicy,
	toWire,
	type ApprovalAnswer,
	type CrewPolicy,
} from "#lib/crew/permissionMode.ts";
import { isUnread, lastActivity, loadSeen, saveSeen } from "#lib/crew/unread.ts";
import { forgetLastOpen, loadLastOpen, saveLastOpen } from "#lib/crew/lastOpen.ts";
import { serverVersionOf } from "#lib/crew/access/serverVersion.ts";
import { pairUrl, type PairStart } from "#lib/settings/mobile.ts";
import {
	holds,
	hostOfKey,
	missingScopeReason,
	serverKey,
	transportOf,
	type DeviceRecord,
	type DeviceScope,
} from "#lib/crew/join/join.ts";
import type { AgentIntegration } from "#lib/stores/agentIntegration.ts";
import type {
	Crewmate,
	AdminAddress,
	CrewServer,
	CrewmateProject,
	CrewmateStatus,
	CrewmateSelection,
	CrewmateTask,
	CrewmateUsageRecord,
	MemoryInfo,
	PermissionMode,
	Routine,
	SessionMode,
	Trigger,
} from "#lib/crew.ts";

export type {
	Crewmate,
	CrewServer,
	CrewmateProject,
	CrewmateSelection,
	CrewmateTask,
	CrewmateUsageRecord,
	Routine,
	Trigger,
	AgentIntegration,
};

export interface ServerEntry {
	/** `""` for local, `"ssh:atlas-crew@server"` for remote. */
	key: string;
	name: string;
	/** The admin address the server was installed with (`crew-servers.json`), when known. */
	admin?: AdminAddress;
	/** What the server lets this computer do, when it was joined with a code (`iroh:` keys); absent over ssh. */
	device?: DeviceRecord;
	crewmates: Crewmate[];
	/** The crew server is paused (`crewmate_list.paused`, `crew_paused`): nothing runs, queues are held. */
	paused?: boolean;
	/** The Atlas version the server runs (`info.version`); absent until read or from a hostd that does not say. */
	version?: string;
	/** The server lists `crewmate_status` in `info.caps`; absent until read (and again after a failed refresh). */
	statusCap?: boolean;
	/** The server lists `approval_records` in `info.caps`: an answer carries the hash of the call it was given for. */
	approvalRecordsCap?: boolean;
	/** The server lists `start_gate` (limits on an automation, #690); read with `statusCap`. */
	startGateCap?: boolean;
	/** The server lists `crew_run_events` (typed run events and the attention list, #696); read with `statusCap`. */
	runCap?: boolean;
	/** The server lists `crew_capabilities` (the registry of MCP servers and grants, #704); read with `statusCap`. */
	capabilitiesCap?: boolean;
	/** The server lists `crew_prs` (ready pull requests and watches, #1236, #1247); read with `statusCap`. */
	prsCap?: boolean;
	/** The server lists `crew_stream` (the reply as it is written, #709); read with `statusCap`. */
	streamCap?: boolean;
	/** The server lists `crew_sync` (a cursor over what changed, #709); read with `statusCap`. */
	syncCap?: boolean;
	/** The cursor of the last `crew_sync` answer: what this desktop holds is current as of it. Kept across a failed
	 * refresh, so a reconnect asks for what changed instead of reading everything. */
	syncCursor?: string;
	/** The server lists `crew_recruit_turn` (the crewmate being recruited answers in its own words); read with `statusCap`. */
	recruitTurnCap?: boolean;
	/** The server lists `crew_trigger_run` ("Run now" on an automation); read with `statusCap`. */
	triggerRunCap?: boolean;
	/** The server lists `crew_audit_chain` (hash-chained audit, signed heads, R14); read with `statusCap`. */
	auditChainCap?: boolean;
	/** The server has `session: fresh | continue` on a crewmate and its automations (`crew_session`, #1063). */
	sessionCap?: boolean;
	/** The server has `session: per_subject` (`crew_session_subject`, #1323): one conversation per issue, pull request or chat. */
	sessionSubjectCap?: boolean;
	/** The server keeps the first mate (`first_mate`, #1259): `crewmate_set_first_mate` and `first_mate` on a listed crewmate. */
	firstMateCap?: boolean;
	sideCap?: boolean;
	/** A task takes any file, not only pictures. */
	filesCap?: boolean;
	/** Logs whose pinned head the server no longer holds (its audit history changed since this computer saw it). */
	auditChanges?: ChainChange[];
	/** The crew's permission policy (`crew_settings_get`); absent until the first read. */
	policy?: CrewPolicy;
	/** The crew groups of this server (`group_list`); empty on a server without groups. */
	groups?: CrewGroup[];
	/** Whether the server reports the `group_status` capability (`group_pause`, `group_resume`); read with the groups. */
	groupStatusCap?: boolean;
	/** Whether the server reports `group_config` (group instructions, secrets and defaults, #805). */
	groupConfigCap?: boolean;
	/** Whether the server reports `crew_org` (teams, charters and `reports_to`, #698). */
	orgCap?: boolean;
	/** Whether the last `crewmate_list` call succeeded. */
	ok: boolean;
	/**
	 * What the server is doing from this desktop: `loading` until the first read settles, `connecting` while hostd says its
	 * tunnel is coming up, `unreachable` for any other failure. Absent in a hand-made entry: read it with `connOf`.
	 */
	conn?: ServerConn;
	/** Why the last `crewmate_list` failed (shown in the sidebar with Retry). */
	error?: string;
	/** It answers, with its crew turned off (`hostd.part_off`): not out of reach. */
	crewOff?: boolean;
	/** When the next automatic read of a failed server happens (ms since the epoch): "Retrying in 4s". */
	retryAt?: number;
	/** A read asked for by a person (Retry, window focus) is in flight: the button shows it. */
	retrying?: boolean;
}

/** `updating`: hostd said it is about to be updated (`hostd_upgrading`, `info.upgrading`) and the window is not over. */
export type ServerConn = "loading" | "connecting" | "updating" | "ok" | "unreachable";

/** How often a server that is being updated is read, to leave "Updating" as soon as it is back. */
const UPDATE_POLL_MS = 2000;

/** How many crewmates' last-read conversations are kept to open at once (each at most 100 tasks). */
const TASK_CACHE_MAX = 24;

/** Build the `host` routing arg for `hostCall`; omit entirely for local. */
function hostArgs(key: string): Record<string, unknown> {
	return key ? { host: key } : {};
}

type TimerHandle = ReturnType<typeof setTimeout>;

/** How long after its `attempt`-th failure in a row a crew server is read again: quick at first, then every half minute. */
export function retryDelayMs(attempt: number): number {
	return Math.min(2000 * 2 ** attempt, 30_000);
}

class CrewStore {
	/** Calls another person answered first, by request id: what the card reads instead of vanishing. */
	settledBy = $state<Record<string, AnsweredApproval>>({});
	/** Counts the `knowledge_changed` pushes: the organization-memory card reads its records again when it moves (#699). */
	knowledgeRevision = $state(0);
	/** Bumped when a server says a plan window moved (#1267): the meters read again. */
	planRevision = $state(0);
	/** All configured crew server entries (local always at index 0). */
	/** Bumped by the `capability_changed` push: a screen that shows the registry reads it again when this moves. */
	capabilitiesRev = $state(0);
	servers = $state<ServerEntry[]>([
		{ key: "", name: "This computer", crewmates: [], ok: true, conn: "loading" },
	]);
	/** Currently selected crewmate. */
	selected = $state<CrewmateSelection | null>(null);
	/** The sidebar's order (first mate, then the list as shown), published by the sidebar (place/order.svelte.ts) for ⌘1…⌘9. */
	sidebarOrder = $state<{ hostKey: string; crewmateId: string }[]>([]);
	/** A task the chat should scroll to and flash once it shows (set by a Board card); cleared by the chat. */
	focusTask = $state<string | null>(null);
	/** Tasks for the selected crewmate, newest first. */
	tasks = $state<CrewmateTask[]>([]);
	tasksLoading = $state(false);
	/** Why the last read of the open crewmate's tasks failed; `""` when it worked (a failure never looks like an empty chat). */
	tasksError = $state("");
	/** The chat of the selected crewmate is what the person is looking at: the Crew workspace is up and shows it. */
	chatInFront = $state(false);
	/** True while the board reads its tasks (cards already held stay on screen meanwhile). */
	boardLoading = $state(false);
	/** The servers whose tasks the board could not read, with the reason; `[]` when every read worked. */
	boardErrors = $state<{ hostKey: string; error: string }[]>([]);
	/** Tasks for ALL crewmates, keyed by `crewmateKey(hostKey, crewmateId)` — drives the board view. */
	boardTasks = $state<Map<string, CrewmateTask[]>>(new Map());
	/** True while CrewBoard is mounted; gate for per-crewmate refresh on crewmate_task events. */
	boardOpen = $state(false);
	/**
	 * What the run events and the streamed reply say of each task, by task id: the one fold the chat, the faces and the
	 * sidebar read (`lib/chat/model.ts`). A turn is replaced, never mutated.
	 */
	runs = new SvelteMap<string, Turn>();
	/** What needs a person, by server (`crew_attention`); `error` when the last read failed (the old list is kept). */
	attention = $state<Record<string, { entries: AttentionEntry[]; readAt: number; error?: string }>>({});

	private off: UnlistenFn[] = [];

	/** Tasks whose events are being read back (`crew_run_since`), and those that missed another while it ran. */
	#resyncing = new Set<string>();
	#regap = new Set<string>();
	/** Tasks whose text is being read back (`crew_text_since`). */
	#textResyncing = new Set<string>();
	/** Servers being caught up (`crew_sync`), and those that were told of another change while it ran. */
	#pulling = new Set<string>();
	#repull = new Set<string>();
	private refreshTimers = new Map<string, TimerHandle>();
	/** key = `crewmateKey`, value = last-seen task ts (ms) */
	#chainChecked = new Map<string, number>();
	#lastSeen = $state<Map<string, number>>(new Map());

	// ─── lifecycle ────────────────────────────────────────────────────────────

	async init() {
		// The server list is rebuilt below: what a reader learned about a server of the same key (no groups, an older
		// server) is not true of the one listed now (#1186: crewGroupStatus.test.ts never read its groups after crewSync.test.ts).
		this.#groupReaders.clear();
		this.#failures.clear();
		this.#restored = false;
		const remote = await invoke<CrewServer[]>("crew_servers_list").catch(() => [] as CrewServer[]);
		// Every entry is made again, this computer's too: what a store held before `init` (crewmates of an earlier list,
		// run capabilities) is not what the servers answer now (#1190: runViews.test.ts left a crewmate of the same id
		// on this computer's entry, so crewSync.test.ts's pushes were taken for it and never asked their server).
		this.servers = [
			{
				key: "",
				name: m.crew_access_this_computer(),
				crewmates: [] as Crewmate[],
				ok: true,
				conn: "loading",
			},
			...remote.map((h) => ({
				key: serverKey(h),
				name: h.name,
				admin: h.admin,
				crewmates: [] as Crewmate[],
				ok: true,
				conn: "loading" as const,
			})),
		];

		this.#lastSeen = loadSeen(localStorage);
		// Loaded ahead, so a notification reads the settings the moment it fires.
		void import("#lib/crew/notify.ts").then((m) => (this.#notify = m)).catch(() => {});
		void import("#lib/stores/agents.svelte.ts").then((m) => (this.#agents = m.agents)).catch(() => {});
		// Listen before the first reads: a server still connecting holds `Promise.all` for up to 20 s, and every push of the
		// servers that already answered would be lost in that window. A second `init` replaces the first one's listeners.
		this.#unlisten();
		this.off.push(
			await listen<{
				ev: string;
				paused?: boolean;
				crewmate_id?: string;
				task?: Pick<CrewmateTask, "id" | "state" | "result" | "error" | "outcome" | "ended_because">;
				pane_key?: string;
				tool_name?: string;
			}>("host://event", (e) => void this.onHostEvent(e.payload)),
			await listen<{ host?: string }>("host://reconnected", (e) => void this.#catchUp(e.payload.host)),
		);
		// A server this computer joined with a code can take the access away: the entry goes, and the person is told.
		this.off.push(
			await listen<{ host: string; name: string }>("crew://removed", (e) => this.#removedBy(e.payload)),
			await listen<{ host: string; device: DeviceRecord }>("crew://device", (e) =>
				this.#patchServer(e.payload.host, { device: e.payload.device }),
			),
		);
		// A removal that happened while the app was closed, or before this listened.
		void invoke<{ host: string; name: string }[]>("crew_servers_take_removed")
			.then((gone) => gone.forEach((g) => this.#removedBy(g)))
			.catch(() => {});
		for (const h of this.servers.filter((s) => transportOf(s.key) === "iroh" && s.key !== "")) {
			void invoke<DeviceRecord | null>("crew_servers_device", { host: h.key }).then((d) => {
				if (d) this.#patchServer(h.key, { device: d });
			});
		}
		// A server that failed is read again when the window comes back to the front and when the network returns.
		if (typeof window !== "undefined") {
			const again = () => void this.retryFailed();
			window.addEventListener("focus", again);
			window.addEventListener("online", again);
			this.off.push(() => {
				window.removeEventListener("focus", again);
				window.removeEventListener("online", again);
			});
		}
		await Promise.all(this.servers.map((h) => this.refreshHost(h.key)));
	}

	#unlisten() {
		this.off.forEach((u) => u());
		this.off = [];
	}

	/** How many scheduled re-reads of a server are waiting: a test file that ends with any left is a leak (test/setup.ts). */
	pendingTimers(): number {
		return this.refreshTimers.size;
	}

	/**
	 * Drop the scheduled re-reads of failed servers, and make the reads still in flight inert: one that fails after this
	 * would schedule a retry that outlives whoever cancelled (a test that must not leave one for the next file).
	 */
	cancelRetries() {
		this.refreshTimers.forEach((t) => clearTimeout(t));
		this.refreshTimers.clear();
		for (const key of this.#updates.keys()) this.#endUpdate(key);
		for (const [key, seq] of this.#readSeq) this.#readSeq.set(key, seq + 1);
	}

	dispose() {
		this.#restored = false;
		this.#unlisten();
		this.cancelRetries();
		this.#taskCache.clear();
	}

	// ─── host management ──────────────────────────────────────────────────────

	/** `admin` is the address the install ran against; it is kept in the registry for Settings. */
	async addServer(host: string, name: string, admin?: AdminAddress): Promise<void> {
		await invoke("crew_servers_add", { host, name, admin: admin ?? null });
		const key = `ssh:${host}`;
		const known = this.servers.find((h) => h.key === key);
		if (known) {
			if (admin) known.admin = admin;
		} else {
			this.servers = [...this.servers, { key, name, admin, crewmates: [], ok: true, conn: "loading" }];
		}
		await this.refreshHost(key);
		// Mac→phone invite: push a computer_invite event to paired phones so they can
		// add the crewmate server without a QR code. Non-critical; ignore failures.
		try {
			const p = await hostCall<PairStart>("mobile_pair_start", { host: key });
			// One server reached both ways is one entry: the node id says whether it is already here over iroh.
			const twin = await invoke<string | null>("crew_servers_set_node", { host, node: p.node_id }).catch(
				() => null,
			);
			if (twin) this.servers = this.servers.filter((h) => h.key !== twin);
			const url = pairUrl(p);
			await hostCall("mobile_invite", { url, name });
		} catch {
			// User can pair manually via Settings → Atlas Crew.
		}
	}

	/**
	 * Join a crew server with the pairing link of `atlas crew pair`, or its six digits and the server's id: this computer
	 * becomes a paired device of that server, with no ssh. A rejection is `{kind, detail}` (`parseJoinError`). `already`:
	 * the server was in the list (over ssh or iroh) and nothing was paired.
	 */
	async joinServer(
		input: string,
		node?: string,
		name?: string,
	): Promise<{ key: string; name: string; already: boolean }> {
		const joined = await invoke<{ key: string; name: string; already: boolean }>("crew_servers_join", {
			input,
			node: node?.trim() || null,
			name: name?.trim() || null,
		});
		await this.adoptJoined(joined);
		return joined;
	}

	/** A server this computer just joined (by code or by invite) is in the list, read, and its device record is on its way. */
	async adoptJoined(joined: { key: string; name: string }): Promise<void> {
		if (!this.servers.some((h) => h.key === joined.key)) {
			this.servers = [
				...this.servers,
				{ key: joined.key, name: joined.name, crewmates: [], ok: true, conn: "loading" },
			];
			void invoke<DeviceRecord | null>("crew_servers_device", { host: joined.key }).then((d) => {
				if (d) this.#patchServer(joined.key, { device: d });
			});
		}
		await this.refreshHost(joined.key);
	}

	/** A server took this computer's access away (or the app learns it did): it leaves the list, with a notice. */
	#removedBy(g: { host: string; name: string }) {
		const had = this.servers.some((h) => h.key === g.host);
		this.servers = this.servers.filter((h) => h.key !== g.host);
		if (this.selected?.hostKey === g.host) this.selected = null;
		if (had || transportOf(g.host) === "iroh") toast.error(m.crew_join_removed({ server: g.name }));
	}

	/** Whether the server is one this computer joined with a code: no ssh, so no install, update or browsers. */
	isJoined(key: string): boolean {
		return key !== "" && transportOf(key) === "iroh";
	}

	/** Why an ssh-only action (install, update, browsers, engine sign-in) is off for `key`; `null` when it is available. */
	ownerOnlyReason(key: string): string | null {
		if (!this.isJoined(key)) return null;
		return m.crew_join_owner_only({ server: this.servers.find((h) => h.key === key)?.name ?? "" });
	}

	/** Why an action that needs `scope` is off for `key`: the device does not hold it. `null` when it may be tried. */
	scopeReason(key: string, scope: DeviceScope): string | null {
		const device = this.servers.find((h) => h.key === key)?.device;
		return holds(device, scope) ? null : missingScopeReason(scope);
	}

	/** Keep (or with `null` forget) the admin address of a crew server, in the registry file. */
	async setAdmin(key: string, admin: AdminAddress | null): Promise<void> {
		await invoke("crew_servers_set_admin", { host: hostOfKey(key), admin });
		const entry = this.servers.find((h) => h.key === key);
		if (entry) entry.admin = admin ?? undefined;
	}

	async removeServer(key: string): Promise<void> {
		if (!key) return; // never remove local
		await invoke("crew_servers_remove", { host: hostOfKey(key) });
		this.servers = this.servers.filter((h) => h.key !== key);
		if (this.selected?.hostKey === key) this.selected = null;
	}

	// ─── crewmate CRUD ─────────────────────────────────────────────────────────────

	async createCrewmate(
		hostKey: string,
		params: {
			name: string;
			role: string;
			agent: string;
			/** Absent: the crew's default mode (`default_approval`) decides. */
			approval?: PermissionMode;
			look?: CrewmateLook;
			/** Linked at creation: one call makes the crewmate whole (hostd checks a folder before it makes anything). */
			project?: CrewmateProject;
			/** Only a client that creates a crewmate before it is set up sends this; recruiting no longer does. */
			setup_step?: string;
			/** `{kind: "agui"}` makes a crewmate on a remote AG-UI agent, with `agui` saying where it is. */
			engine?: { kind: string };
			agui?: {
				url: string;
				auth?: { header: string; scheme?: string; secret: string } | null;
				tools?: "atlas" | "none";
			};
		},
	): Promise<string> {
		const p = params.agent ? params : { ...params, agent: undefined };
		const r = await hostCall<Crewmate>("crewmate_create", {
			...hostArgs(hostKey),
			...this.#wire(hostKey, p),
		});
		await this.refreshHost(hostKey);
		return r.id;
	}

	async updateCrewmate(
		hostKey: string,
		id: string,
		patch: Partial<{
			name: string;
			role: string;
			agent: string;
			approval: PermissionMode;
			look: CrewmateLook;
			project: CrewmateProject | null;
			/** The agent writes a `spoken:` line for the chat's "Read replies aloud". */
			spoken_replies: boolean;
			/** Whether its tasks start a conversation of their own or carry on the last one. */
			session: SessionMode;
			/** Pass `null` to clear the setup step (mark setup complete). */
			setup_step: string | null;
		}>,
	): Promise<void> {
		await hostCall("crewmate_update", { ...hostArgs(hostKey), id, ...this.#wire(hostKey, patch) });
		await this.refreshHost(hostKey);
	}

	/** Switch a crewmate's permission mode (`crewmate_set_approval`); a refusal rejects with hostd's coded error, read in the catalog. */
	async setMode(hostKey: string, id: string, mode: PermissionMode): Promise<void> {
		await hostCall("crewmate_set_approval", {
			...hostArgs(hostKey),
			id,
			mode: toWire(mode, this.policyOf(hostKey)),
		});
		await this.refreshHost(hostKey);
	}

	/** Turn a crewmate's containers on or off (`crewmate_limits_set {containers}`); a refusal rejects with hostd's coded error. */
	async setContainers(hostKey: string, id: string, containers: boolean): Promise<void> {
		await hostCall("crewmate_limits_set", { ...hostArgs(hostKey), id, containers });
		await this.refreshHost(hostKey);
	}

	#wire<T extends { approval?: PermissionMode }>(hostKey: string, p: T) {
		return p.approval ? { ...p, approval: toWire(p.approval, this.policyOf(hostKey)) } : p;
	}

	/** The crew policy of a server, or the defaults while it is not read yet (or its hostd predates modes). */
	policyOf(hostKey: string): CrewPolicy {
		return this.servers.find((h) => h.key === hostKey)?.policy ?? DEFAULT_POLICY;
	}

	/** Read a server's crew policy again (`crew_settings_get`); a failure keeps the last one. */
	async loadPolicy(hostKey: string): Promise<void> {
		try {
			const policy = parsePolicy(
				await hostCall<Record<string, unknown>>("crew_settings_get", hostArgs(hostKey)),
			);
			this.#setPolicy(hostKey, policy);
		} catch {
			/* the crewmate list says whether the server is reachable */
		}
	}

	/** Change the crew policy (`crew_settings_set`); the reply is the new one. */
	async setPolicy(hostKey: string, patch: Partial<CrewPolicy>): Promise<void> {
		const old = this.policyOf(hostKey);
		const r = await hostCall<Record<string, unknown>>("crew_settings_set", {
			...hostArgs(hostKey),
			...patch,
			...(patch.default_approval ? { default_approval: toWire(patch.default_approval, old) } : {}),
			// An old server's two switches are our one: Bypass off must leave no crewmate running unasked.
			...(patch.allow_bypass !== undefined && old.allow_full_bypass !== undefined
				? { allow_full_bypass: patch.allow_bypass }
				: {}),
		});
		this.#setPolicy(hostKey, parsePolicy(r));
		// Taking Bypass off the crew moves its crewmates to Ask: the list says which.
		await this.refreshHost(hostKey);
	}

	#setPolicy(hostKey: string, policy: CrewPolicy) {
		const idx = this.servers.findIndex((h) => h.key === hostKey);
		if (idx >= 0) this.servers[idx] = { ...this.servers[idx], policy };
	}

	async deleteCrewmate(hostKey: string, id: string): Promise<void> {
		await hostCall("crewmate_delete", { ...hostArgs(hostKey), id });
		if (this.selected?.hostKey === hostKey && this.selected?.crewmateId === id) this.selected = null;
		await this.refreshHost(hostKey);
	}

	// ─── pause ────────────────────────────────────────────────────────────────

	/** Kill switch: cancel every running task on this server and hold its queues until `resumeServer`. */
	async pauseServer(hostKey: string): Promise<void> {
		await hostCall("crew_pause", hostArgs(hostKey));
		await this.refreshHost(hostKey);
	}

	async resumeServer(hostKey: string): Promise<void> {
		await hostCall("crew_resume", hostArgs(hostKey));
		await this.refreshHost(hostKey);
	}

	isPaused(hostKey: string): boolean {
		return this.servers.find((h) => h.key === hostKey)?.paused === true;
	}

	/** Any server paused: the workspace banner. */
	get anyPaused(): boolean {
		return anyPaused(this.servers);
	}

	// ─── crewmate status ──────────────────────────────────────────────────────

	/** The standing of `c` on `hostKey`: always active on a crew server without the capability (no badge there). */
	statusOf(hostKey: string, c: Crewmate): CrewmateStatus {
		return this.servers.find((h) => h.key === hostKey)?.statusCap === true ? statusOf(c) : "active";
	}

	/** What a person may do to `c`: nothing on a server without the capability or for a status this build does not know. */
	statusActionsOf(hostKey: string, c: Crewmate): StatusAction[] {
		return statusActions(statusOf(c), this.servers.find((h) => h.key === hostKey)?.statusCap === true);
	}

	/** Pause, resume, restore or archive one crewmate; a refusal rejects with hostd's (coded) error. */
	async setStatus(hostKey: string, id: string, action: StatusAction): Promise<void> {
		await hostCall(STATUS_COMMAND[action], { ...hostArgs(hostKey), id });
		await this.refreshHost(hostKey);
		if (this.selected?.hostKey === hostKey && this.selected.crewmateId === id) await this.loadTasks();
	}

	/** What the header of group `id` offers: nothing on a server without `group_status`. */
	groupActionsOf(hostKey: string, id: string): GroupAction[] {
		const h = this.servers.find((s) => s.key === hostKey);
		const g = h?.groups?.find((x) => x.id === id);
		return g ? groupActions(g.status, h?.groupStatusCap === true) : [];
	}

	/** Pause or resume a whole group; a refusal rejects with hostd's (coded) error. */
	async setGroupStatus(hostKey: string, id: string, action: GroupAction): Promise<void> {
		await hostCall(GROUP_STATUS_COMMAND[action], { ...hostArgs(hostKey), id });
		await this.refreshHost(hostKey);
		if (this.selected?.hostKey === hostKey) await this.loadTasks();
	}

	// ─── group instructions, secrets and defaults (#805) ───────────────────────

	/** Whether the server of `hostKey` can edit what a group carries for its members. */
	groupConfigOf(hostKey: string): boolean {
		return this.servers.find((s) => s.key === hostKey)?.groupConfigCap === true;
	}

	/** The repositories of group `id` as the server keeps them, `undefined` for a group it did not list. */
	groupProjects(hostKey: string, id: string): string[] | undefined {
		return this.servers.find((s) => s.key === hostKey)?.groups?.find((g) => g.id === id)?.projects;
	}

	/** Replace a group's repositories (`group_update`); a refusal rejects with hostd's (coded) error. */
	async setGroupProjects(hostKey: string, id: string, projects: string[]): Promise<void> {
		await hostCall("group_update", { ...hostArgs(hostKey), id, projects });
		await this.refreshHost(hostKey);
	}

	/** Whether the server of `hostKey` has teams and a place for every crewmate (`crew_org`, #698); the commands are in `crew/org/orgActions.ts`. */
	orgCapOf(hostKey: string): boolean {
		return this.servers.find((s) => s.key === hostKey)?.orgCap === true;
	}

	// ─── tasks ────────────────────────────────────────────────────────────────

	/**
	 * Send a task to `to` (the open crewmate by default). Resolves with the task hostd made, already in the open
	 * chat's list, so a bubble waiting for it can give way to it at once; the lists are read again behind it.
	 * `followUpOf`: a finished task of that crewmate this one continues (hostd starts it from that task's work).
	 * `readOnly`: the task only looks (`crewmate_task {read_only}`).
	 */
	async sendTask(
		prompt: string,
		images: PendingImage[] = [],
		ui = false,
		dictated = false,
		to: { hostKey: string; crewmateId: string } | null = this.selected,
		followUpOf?: string,
		readOnly = false,
		route?: "auto" | "after",
	): Promise<CrewmateTask | undefined> {
		if (!to) return;
		const { hostKey, crewmateId } = to;
		// Held here while its server is being updated: the daemon going down takes nothing new.
		const updated = this.whenUpdated(hostKey);
		if (updated) await updated;
		const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
		const target = { ...hostArgs(hostKey), id: crewmateId };
		const attachments = await toSent(
			images,
			(cmd, args) => hostCall(cmd, args),
			() => crypto.randomUUID(),
			target,
		);
		// A retry of the same words reuses the id: after a lost reply hostd answers with the first task.
		const reply = await withCommandId(
			`task:${hostKey}:${crewmateId}:${ui}:${dictated}:${readOnly}:${followUpOf ?? ""}:${route ?? ""}:${prompt}`,
			(command_id) =>
				hostCall<{ task?: CrewmateTask } | null>("crewmate_task", {
					...target,
					prompt,
					source: "desktop",
					tz,
					attachments,
					...(ui ? { ui } : {}),
					// Part of the prompt was spoken: hostd tells the agent to expect homophones.
					...(dictated ? { dictated } : {}),
					// Only looks: hostd refuses every call that is not a read. An older server ignores the field.
					...(readOnly ? { read_only: true } : {}),
					...(followUpOf ? { follow_up_of: followUpOf } : {}),
					// Answered at once when the crewmate cannot start it now. An older server ignores the field.
					...(route ? { route } : {}),
					command_id,
				}),
		);
		const task = reply?.task ? normalizeTask(reply.task) : undefined;
		const open = () => this.selected?.hostKey === hostKey && this.selected.crewmateId === crewmateId;
		if (task && open()) this.tasks = mergeTasks(this.tasks, [task]);
		const refresh = this.refreshHost(hostKey).then(() => (open() ? this.loadTasks() : undefined));
		// A reply without the task (an older hostd) is read back from the list before the caller sees it sent.
		if (task) void refresh;
		else await refresh;
		return task;
	}

	async cancelTask(taskId: string): Promise<void> {
		if (!this.selected) return;
		const { hostKey, crewmateId } = this.selected;
		await withCommandId(`cancel:${hostKey}:${crewmateId}:${taskId}`, (command_id) =>
			hostCall("crewmate_cancel", { ...hostArgs(hostKey), id: crewmateId, task: taskId, command_id }),
		);
		await this.loadTasks();
	}

	/** One crewmate's tasks from hostd, newest first, timestamps already in ms. */
	private async fetchTasks(hostKey: string, crewmateId: string, limit: number): Promise<CrewmateTask[]> {
		const r = await hostCall<{ tasks: CrewmateTask[] }>("crewmate_tasks", {
			...hostArgs(hostKey),
			id: crewmateId,
			limit,
		});
		return parseTasks(r.tasks);
	}

	/** The latest `loadTasks`: an answer to an older one is for a list nobody is waiting for. */
	#taskReads = 0;

	/**
	 * What was last read of each crewmate's tasks (newest first): opening one shows its conversation at once and
	 * `loadTasks` replaces it with hostd's answer. The most recently used `TASK_CACHE_MAX` crewmates are kept.
	 */
	#taskCache = new Map<string, CrewmateTask[]>();
	#prefetching = new Set<string>();

	#cacheTasks(hostKey: string, crewmateId: string, tasks: CrewmateTask[]) {
		const key = crewmateKey(hostKey, crewmateId);
		this.#taskCache.delete(key);
		this.#taskCache.set(key, tasks);
		while (this.#taskCache.size > TASK_CACHE_MAX) {
			const oldest = this.#taskCache.keys().next().value;
			if (oldest === undefined) break;
			this.#taskCache.delete(oldest);
		}
	}

	hasCachedTasks(hostKey: string, crewmateId: string): boolean {
		return this.#taskCache.has(crewmateKey(hostKey, crewmateId));
	}

	/** Read a crewmate's tasks ahead (the pointer is on its row), so opening it shows its conversation at once. */
	async prefetchTasks(hostKey: string, crewmateId: string): Promise<void> {
		const key = crewmateKey(hostKey, crewmateId);
		if (this.#taskCache.has(key) || this.#prefetching.has(key)) return;
		this.#prefetching.add(key);
		try {
			const list = await this.fetchTasks(hostKey, crewmateId, 100);
			if (!this.#taskCache.has(key)) this.#cacheTasks(hostKey, crewmateId, list);
		} catch {
			// A read ahead that fails costs nothing: opening the crewmate reads it again and says what went wrong.
		} finally {
			this.#prefetching.delete(key);
		}
	}

	async loadTasks(): Promise<void> {
		if (!this.selected) return;
		const { hostKey, crewmateId } = this.selected;
		const read = ++this.#taskReads;
		this.tasksLoading = true;
		try {
			const list = await this.fetchTasks(hostKey, crewmateId, 100);
			// The person moved on (another crewmate, or a newer read of this one): this list is not theirs any more.
			const now = this.selected;
			if (read !== this.#taskReads || now?.hostKey !== hostKey || now.crewmateId !== crewmateId) return;
			this.tasks = list;
			this.tasksError = "";
			this.#cacheTasks(hostKey, crewmateId, list);
			// The newest few show their tool rows: read them back when the desktop did not see them run.
			for (const t of this.tasks.slice(0, 5)) this.ensureRun(crewmateId, t.id);
			// A reply being written when the chat opens: read what hostd holds of it, the pushes carry the rest.
			for (const t of this.tasks.filter((x) => x.state === "running").slice(0, 2))
				this.ensureText(crewmateId, t.id);
		} catch (e) {
			// The tasks held stay on screen; the thread says the read failed (never the empty "first meeting" of a crewmate with history).
			if (read === this.#taskReads) this.tasksError = errText(e);
		} finally {
			if (read === this.#taskReads) this.tasksLoading = false;
		}
	}

	/** Read the open crewmate's tasks again after a failure (the thread's Retry). */
	retryTasks(): Promise<void> {
		return this.loadTasks();
	}

	// ─── run events and what needs a person (N2, #696) ───────────────────────

	/** The server of `crewmateId`; the events name none (like every crew event). */
	private hostKeyOf(crewmateId: string): string | undefined {
		return this.allCrewmates.find((b) => b.crewmate.id === crewmateId)?.hostKey;
	}

	/** The fold, loaded with the first event. Events keep their order: each waits on the same promise. */
	#folding?: Promise<typeof import("#lib/crew/run/fold.ts")>;
	#loadFold() {
		return (this.#folding ??= import("#lib/crew/run/fold.ts"));
	}

	/** Keep what a fold made of a task's turn; `true` when something earlier is missing. */
	#keep(out: Folded): boolean {
		if (out.turn !== this.runs.get(out.taskId)) this.runs.set(out.taskId, out.turn);
		return out.gap;
	}

	/** One `crew_run` push: applied to its task; a number that skips reads the missed ones back. */
	private async onRun(raw: unknown): Promise<void> {
		const { foldLine } = await this.#loadFold();
		const out = foldLine(this.runs, raw);
		if (!out || !this.#keep(out)) return;
		if (this.#resyncing.has(out.taskId)) this.#regap.add(out.taskId);
		else await this.resyncRun((raw as { crewmate_id?: string }).crewmate_id ?? "", out.taskId);
	}

	/**
	 * Read a task's events after what is held (`crew_run_since`) until none is left: a push was missed, or the chat opened
	 * on a task that ran before. A server without the capability, or one that fails, leaves the task as it is (the task
	 * itself still says where it stands).
	 */
	async resyncRun(crewmateId: string, taskId: string): Promise<void> {
		const hostKey = this.hostKeyOf(crewmateId);
		if (hostKey === undefined || !this.servers.find((h) => h.key === hostKey)?.runCap) return;
		if (this.#resyncing.has(taskId)) return;
		this.#resyncing.add(taskId);
		try {
			for (;;) {
				const reply = await hostCall<{ events: unknown[]; more?: boolean }>("crew_run_since", {
					...hostArgs(hostKey),
					id: crewmateId,
					task: taskId,
					seq: this.runs.get(taskId)?.seq ?? 0,
				});
				const { foldLine } = await this.#loadFold();
				for (const raw of reply.events) {
					const out = foldLine(this.runs, raw);
					if (out) this.#keep(out);
				}
				// A push that skipped while this read was in flight: read again.
				if (!reply.more && !this.#regap.delete(taskId)) break;
			}
		} catch {
			/* keep what the pushes gave */
		} finally {
			this.#resyncing.delete(taskId);
			this.#regap.delete(taskId);
		}
	}

	/** Load a task's events when the desktop has none of them (a task that ran before it opened). */
	ensureRun(crewmateId: string, taskId: string): void {
		if (!this.runs.get(taskId)?.seq) void this.resyncRun(crewmateId, taskId);
	}

	/** Read what needs a person on `hostKey`, or on every server that has the list; a failure keeps the last list. */
	async loadAttention(hostKey?: string): Promise<void> {
		const keys = hostKey !== undefined ? [hostKey] : this.servers.filter((h) => h.runCap).map((h) => h.key);
		await Promise.all(
			keys.map(async (key) => {
				const kept = this.attention[key]?.entries ?? [];
				const firstRead = this.attention[key] === undefined;
				try {
					const entries = parseAttention(await hostCall<unknown>("crew_attention", hostArgs(key)));
					if (!entries) throw new Error("crew_attention: not a list");
					// What was already waiting when the server was first read is history; what shows up later is news.
					// A `merge_ready` entry with nothing ready asks for nothing yet: it chimes when something is.
					const asking = entries.filter((e) => e.ready !== 0);
					if (firstRead) crewSounds.remember(asking.map((e) => e.id));
					else {
						for (const e of asking) {
							crewSounds.announce({
								kind: "needs_you",
								key: e.id,
								ageS: e.ageS,
								watching: this.watching(e.crewmateId),
							});
						}
					}
					this.attention[key] = { entries, readAt: Date.now() };
				} catch (e) {
					this.attention[key] = { entries: kept, readAt: Date.now(), error: errText(e) };
				}
			}),
		);
	}

	/** The window is focused on this crewmate's own chat: it is already in front of the person, so no chime. */
	private watching(crewmateId: string | undefined): boolean {
		return (
			this.chatInFront &&
			this.selected?.crewmateId === crewmateId &&
			typeof document !== "undefined" &&
			document.hasFocus()
		);
	}

	/** What needs a person across every server, oldest first. */
	get attentionEntries(): Array<{ hostKey: string; entry: AttentionEntry; readAt: number }> {
		return Object.entries(this.attention)
			.flatMap(([hostKey, a]) => a.entries.map((entry) => ({ hostKey, entry, readAt: a.readAt })))
			.sort((a, b) => a.entry.since - b.entry.since);
	}

	/** Whether the last read of any server's attention list failed. */
	get attentionError(): string | undefined {
		return Object.values(this.attention).find((a) => a.error)?.error;
	}

	/** The crewmates working now, with the call each is in the middle of when run events say so. */
	get working(): Array<{ hostKey: string; crewmate: Crewmate; row?: ToolItem; startedAt?: number }> {
		return this.allCrewmates
			.filter(({ crewmate: c }) => c.state === "working" && c.running_task)
			.map(({ hostKey, crewmate }) => {
				const row = currentCall(this.runs.get(crewmate.running_task?.id ?? ""));
				return { hostKey, crewmate, row };
			});
	}

	// ─── the reply as it is written, and what changed while away (R12, #709) ─────────────────────────────

	/** One `crew_text` push: appended to its task's message; a hole reads the rest back. */
	private async onText(raw: unknown): Promise<void> {
		const { parseChunk, foldChunk } = await this.#loadFold();
		const chunk = parseChunk(raw);
		if (!chunk) return;
		if (this.#keep(foldChunk(this.runs, chunk))) {
			const crewmateId = (raw as { crewmate_id?: string }).crewmate_id ?? "";
			await this.resyncText(crewmateId, chunk.turn, chunk.message_id);
		}
	}

	/** Read what hostd holds of a running task's text from where this desktop is (`crew_text_since`). */
	async resyncText(crewmateId: string, taskId: string, messageId?: string): Promise<void> {
		const hostKey = this.hostKeyOf(crewmateId);
		if (hostKey === undefined || !this.servers.find((h) => h.key === hostKey)?.streamCap) return;
		if (this.#textResyncing.has(taskId)) return;
		this.#textResyncing.add(taskId);
		try {
			for (;;) {
				const from = messageId ? resumePoint(this.runs.get(taskId)?.live, messageId) : undefined;
				const reply = parseTextSince(
					await hostCall<unknown>("crew_text_since", {
						...hostArgs(hostKey),
						id: crewmateId,
						task: taskId,
						...(from ? { message: from.message, offset: from.offset } : {}),
					}),
				);
				// A settled task's reply is the task's own: nothing to read.
				if (!reply || reply.settled) return;
				const { foldChunk } = await this.#loadFold();
				for (const m of reply.messages) {
					const { message_id, start: offset, text, ended: end, truncated } = m;
					const chunk = { turn: taskId, message_id, offset, text, end, truncated, after_seq: 0 };
					this.#keep(foldChunk(this.runs, chunk));
				}
				if (!reply.more) return;
				messageId = reply.messages.at(-1)?.message_id ?? messageId;
			}
		} catch {
			/* keep what the pushes gave */
		} finally {
			this.#textResyncing.delete(taskId);
		}
	}

	/** Load what hostd holds of a task's text when this desktop has none of it (a chat opened while the reply is written). */
	ensureText(crewmateId: string, taskId: string): void {
		if (!this.runs.get(taskId)?.live) void this.resyncText(crewmateId, taskId);
	}

	/** Whether `key`'s server can be caught up with `crew_sync` and this desktop holds a cursor for it. */
	private syncing(key: string): boolean {
		const h = this.servers.find((s) => s.key === key);
		return h?.syncCap === true && h.syncCursor !== undefined;
	}

	/** Take the first cursor of a server, then read its data: a change in between is delivered twice, never lost. */
	private async startSync(key: string): Promise<void> {
		try {
			const first = parseSync(await hostCall<unknown>("crew_sync", hostArgs(key)));
			if (!first) return;
			this.#patchServer(key, { syncCursor: first.cursor });
		} catch {
			return;
		}
		await this.refreshHost(key);
		if (this.selected?.hostKey === key) await this.loadTasks();
	}

	/** hostd of `host`, or a part of it, went away or is back: what changed meanwhile was pushed to nobody. */
	async #catchUp(host = "local"): Promise<void> {
		const key = host === "local" ? "" : host;
		const conn = this.servers.find((h) => h.key === key)?.conn;
		// The first read is on its way.
		if (!conn || conn === "loading") return;
		if (this.syncing(key)) return this.pullSync(key);
		await this.refreshHost(key);
		if (this.selected?.hostKey === key) await this.loadTasks();
	}

	/** The crewmates whose tasks this desktop shows: the one open, and (while the board is open) the others, at most 8. */
	private watched(key: string): string[] {
		const ids: string[] = [];
		if (this.selected?.hostKey === key) ids.push(this.selected.crewmateId);
		if (this.boardOpen) {
			for (const b of this.allCrewmates)
				if (b.hostKey === key && !ids.includes(b.crewmate.id)) ids.push(b.crewmate.id);
		}
		return ids.slice(0, 8);
	}

	/** Catch `key`'s server up from the cursor: what changed comes back (rows, tasks), never every crewmate and every task. */
	async pullSync(key: string): Promise<void> {
		if (this.#pulling.has(key)) {
			this.#repull.add(key);
			return;
		}
		this.#pulling.add(key);
		try {
			do {
				this.#repull.delete(key);
				await this.pullOnce(key);
			} while (this.#repull.has(key));
		} finally {
			this.#pulling.delete(key);
		}
	}

	private async pullOnce(key: string): Promise<void> {
		for (;;) {
			const since = this.servers.find((s) => s.key === key)?.syncCursor;
			let reply;
			try {
				reply = parseSync(
					await hostCall<unknown>("crew_sync", { ...hostArgs(key), since, watch: this.watched(key) }),
				);
			} catch {
				// Unreachable: the crewmate list says so, and the cursor stays for the reconnect.
				await this.refreshHost(key);
				return;
			}
			if (!reply) return;
			if (reply.state === "unchanged") {
				this.#patchServer(key, { syncCursor: reply.cursor });
				return;
			}
			if (reply.state === "snapshot") {
				// hostd restarted, or this cursor is older than what it keeps: read everything as before, from the new cursor.
				this.#patchServer(key, { syncCursor: reply.cursor });
				await this.refreshHost(key);
				if (this.selected?.hostKey === key) await this.loadTasks();
				if (this.boardOpen) await this.loadBoardTasks();
				return;
			}
			this.applyDelta(key, reply);
			this.#patchServer(key, { syncCursor: reply.cursor });
			if (!reply.more) return;
		}
	}

	private applyDelta(
		key: string,
		d: Extract<NonNullable<ReturnType<typeof parseSync>>, { state: "delta" }>,
	): void {
		const idx = this.servers.findIndex((h) => h.key === key);
		if (idx < 0) return;
		const { crewmates } = parseCrewList({ crewmates: d.crewmates as Crewmate[] });
		const merged = mergeRows(this.servers[idx].crewmates, crewmates, d.removed);
		if (this.servers[idx].ok) crewLife.observe(key, this.servers[idx].crewmates, merged);
		this.servers[idx] = {
			...this.servers[idx],
			crewmates: merged,
			...(d.crew ? { paused: d.crew.paused } : {}),
			ok: true,
			conn: "ok",
			error: undefined,
			retryAt: undefined,
		};
		// The tasks that came whole replace what is held; a crewmate whose other tasks changed is read again.
		const byCrewmate = new Map<string, CrewmateTask[]>();
		for (const t of d.tasks) {
			const list = byCrewmate.get(t.crewmate_id) ?? [];
			list.push(t.task as unknown as CrewmateTask);
			byCrewmate.set(t.crewmate_id, list);
		}
		const selected = this.selected;
		for (const [crewmateId, rows] of byCrewmate) {
			const tasks = parseTasks(rows);
			if (selected?.hostKey === key && selected.crewmateId === crewmateId) {
				this.tasks = mergeTasks(this.tasks, tasks);
			} else {
				// A crewmate whose conversation is kept to open at once stays current, so reopening it shows this too.
				const cached = this.#taskCache.get(crewmateKey(key, crewmateId));
				if (cached) this.#taskCache.set(crewmateKey(key, crewmateId), mergeTasks(cached, tasks));
			}
			const bk = crewmateKey(key, crewmateId);
			if (this.boardTasks.has(bk)) {
				const next = new Map(this.boardTasks);
				next.set(bk, mergeTasks(this.boardTasks.get(bk) ?? [], tasks));
				this.boardTasks = next;
			}
		}
		for (const crewmateId of d.tasks_changed) {
			if (selected?.hostKey === key && selected.crewmateId === crewmateId) void this.loadTasks();
			if (this.boardOpen) void this.refreshCrewmateBoardTasks(crewmateId);
		}
		if (d.groups.length > 0) void this.loadGroups(key);
	}

	// ─── board tasks ──────────────────────────────────────────────────────────

	/** The latest `loadBoardTasks`: an older one finishing late must not clear `boardLoading` of the newer. */
	#boardReads = 0;

	/**
	 * Read the tasks of every crewmate on every server (`boardTasks`). Every mount of the board (and Organization) calls
	 * it: it always asks again, the cards held stay on screen meanwhile, and a crewmate that appeared since is read too.
	 * A server that fails is named in `boardErrors`; what was held of its crewmates is kept.
	 */
	async loadBoardTasks(): Promise<void> {
		const read = ++this.#boardReads;
		this.boardLoading = true;
		const entries = this.allCrewmates;
		const results = await Promise.allSettled(
			entries.map(async ({ hostKey, crewmate }) => ({
				key: crewmateKey(hostKey, crewmate.id),
				tasks: await this.fetchTasks(hostKey, crewmate.id, 50),
			})),
		);
		const next = new Map(this.boardTasks);
		const errors = new Map<string, string>();
		results.forEach((r, i) => {
			if (r.status === "fulfilled") next.set(r.value.key, r.value.tasks);
			else if (!errors.has(entries[i].hostKey)) errors.set(entries[i].hostKey, errText(r.reason));
		});
		this.boardTasks = next;
		if (read !== this.#boardReads) return;
		this.boardErrors = [...errors].map(([hostKey, error]) => ({ hostKey, error }));
		this.boardLoading = false;
	}

	async refreshCrewmateBoardTasks(crewmateId: string): Promise<void> {
		const entry = this.allCrewmates.find((b) => b.crewmate.id === crewmateId);
		if (!entry) return;
		const { hostKey, crewmate } = entry;
		try {
			const next = new Map(this.boardTasks);
			next.set(crewmateKey(hostKey, crewmate.id), await this.fetchTasks(hostKey, crewmate.id, 50));
			this.boardTasks = next;
		} catch {
			// keep stale data on error
		}
	}

	/** Flat list of {hostKey, crewmate, task} entries for all crewmates — input to boardColumns(). */
	get boardEntries(): Array<{ hostKey: string; crewmate: Crewmate; task: CrewmateTask }> {
		return this.allCrewmates.flatMap(({ hostKey, crewmate }) =>
			(this.boardTasks.get(crewmateKey(hostKey, crewmate.id)) ?? []).map((task) => ({
				hostKey,
				crewmate,
				task,
			})),
		);
	}

	// ─── memory ───────────────────────────────────────────────────────────────

	/** The notes and, from a server that reports it, their size against the cap. */
	async getMemory(): Promise<{ text: string; info: MemoryInfo | null }> {
		if (!this.selected) return { text: "", info: null };
		const r = await hostCall<{ text: string; memory?: MemoryInfo }>("crewmate_memory", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
		});
		return { text: r.text ?? "", info: r.memory ?? null };
	}

	/** What hostd moved out of the notes so far (`memory.archive.md`). */
	async getMemoryArchive(): Promise<string> {
		if (!this.selected) return "";
		const r = await hostCall<{ text: string }>("crewmate_memory", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
			archive: true,
		});
		return r.text ?? "";
	}

	/** Move the oldest sections of the notes to the archive; `moved_bytes` is how much went. Refused while a task runs (`crew.memory.busy`). */
	async archiveMemory(): Promise<{ moved_bytes: number; kept_bytes: number; archive_bytes: number }> {
		if (!this.selected) return { moved_bytes: 0, kept_bytes: 0, archive_bytes: 0 };
		return hostCall("crewmate_memory_archive", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
		});
	}

	async setMemory(text: string): Promise<void> {
		if (!this.selected) return;
		await hostCall("crewmate_memory_set", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
			text,
		});
	}

	// ─── triggers ─────────────────────────────────────────────────────────────

	async setTriggers(triggers: Trigger[]): Promise<void> {
		if (!this.selected) return;
		await hostCall("crewmate_triggers_set", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
			triggers,
		});
		await this.refreshHost(this.selected.hostKey);
	}

	/** "Run now": start one automation of the open crewmate through the server's start gate. The id of the task. */
	async runTrigger(triggerId: string): Promise<string> {
		if (!this.selected) throw new Error("no crewmate selected");
		const { hostKey, crewmateId } = this.selected;
		const r = await hostCall<{ task_id: string }>("crewmate_trigger_run", {
			...hostArgs(hostKey),
			id: crewmateId,
			trigger: triggerId,
		});
		await this.refreshHost(hostKey);
		return r.task_id;
	}

	// (setRoutines removed — call setTriggers with ScheduleTrigger[] instead)

	// ─── ask answers ──────────────────────────────────────────────────────────

	/**
	 * Answer a pending ask card. Pass `key` (option key) XOR `text` (free-text).
	 * Wire: CrewmateAnswer { id, ask_id, key } or { id, ask_id, text }
	 */
	async crewmateAnswer(askId: string, opts: { key?: string; text?: string }): Promise<void> {
		if (!this.selected) return;
		const { hostKey, crewmateId } = this.selected;
		await withCommandId(`ask:${hostKey}:${crewmateId}:${askId}`, (command_id) =>
			hostCall("crewmate_answer", {
				...hostArgs(hostKey),
				id: crewmateId,
				ask_id: askId,
				...opts,
				command_id,
			}),
		);
		void this.loadTasks();
	}

	// ─── usage ────────────────────────────────────────────────────────────────

	/** Returns `{ records: CrewmateUsageRecord[] }`. `id` omitted = all crewmates on host. */
	async getUsage(opts?: { since?: number }): Promise<{ records: CrewmateUsageRecord[] }> {
		if (!this.selected) return { records: [] };
		return hostCall<{ records: CrewmateUsageRecord[] }>("crewmate_usage", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
			...(opts?.since ? { since: opts.since } : {}),
		});
	}

	// ─── audit ────────────────────────────────────────────────────────────────

	/** The selected crewmate's append-only audit, newest first (`crewmate_audit`); the Audit section filters by kind client-side. */
	async getAudit(opts?: { limit?: number }): Promise<AuditEntry[]> {
		if (!this.selected) return [];
		const reply = await hostCall<unknown>("crewmate_audit", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
			limit: opts?.limit ?? 500,
		});
		return parseAudit(reply);
	}

	// ─── audit chain (R14) ─────────────────────────────────────────────────────

	/**
	 * The owner-side pins of the audit: on every sync, ask for the head of every log, give back the heads this computer
	 * remembers, check the lines the server returns for each (`judgePins`) and keep the heads. A log the server no
	 * longer proves a pinned line of is a loud chip and one notification: the history was cut or rewritten.
	 */
	async checkAuditChain(key: string, force = false): Promise<void> {
		if (!this.servers.find((h) => h.key === key)?.auditChainCap) return;
		// Reading a log to check a pin costs the server a file read: a sync that is not a person opening the audit
		// does it at most once a minute per server.
		const at = Date.now();
		if (!force && at - (this.#chainChecked.get(key) ?? 0) < 60_000) return;
		this.#chainChecked.set(key, at);
		// The pin logic is loaded on first use: the startup bundle does not carry it.
		const { syncAuditChain } = await import("#lib/crew/settings/auditChain.ts");
		const changes = await syncAuditChain(key, (cmd, args) => hostCall(cmd, { ...hostArgs(key), ...args }));
		const idx = this.servers.findIndex((h) => h.key === key);
		if (!changes || idx < 0) return;
		this.servers[idx] = { ...this.servers[idx], auditChanges: changes };
	}

	/**
	 * The person confirmed a changed history: the server records who accepted it (`crew_audit_accept`), then this
	 * computer forgets the failed pins; the next sync pins the current heads. A server that cannot record it is not
	 * accepted (the warning stays).
	 */
	async acceptAuditHistory(key: string, changes?: ChainChange[]): Promise<void> {
		const idx = this.servers.findIndex((h) => h.key === key);
		if (idx < 0) return;
		const { acceptAuditChain } = await import("#lib/crew/settings/auditChain.ts");
		try {
			await acceptAuditChain(key, changes ?? this.servers[idx].auditChanges ?? [], (cmd, args) =>
				hostCall(cmd, { ...hostArgs(key), ...args }),
			);
			this.servers[idx] = { ...this.servers[idx], auditChanges: [] };
		} finally {
			// What was accepted is gone from the list and what the server refused is still there: look again either way.
			await this.checkAuditChain(key, true);
		}
	}

	/** `crew_audit_verify` for the selected crewmate's log (and its key custody), for the Audit section. */
	async verifyAuditChain(): Promise<unknown> {
		if (!this.selected) return null;
		return hostCall("crew_audit_verify", {
			...hostArgs(this.selected.hostKey),
			id: this.selected.crewmateId,
		});
	}

	// ─── approvals ────────────────────────────────────────────────────────────

	async approve(paneKey: string, req: string, answer: ApprovalAnswer): Promise<void> {
		if (!this.selected) return;
		const { hostKey } = this.selected;
		const bound = this.servers.find((h) => h.key === hostKey)?.approvalRecordsCap === true;
		const args = approveArgs(paneKey, req, answer, bound);
		await withCommandId(`approve:${hostKey}:${req}`, (command_id) =>
			hostCall("agent_approve", { ...hostArgs(hostKey), ...args, command_id }),
		);
		this.scheduleRefresh(this.selected.hostKey, 500);
	}

	/**
	 * The whole input of a held call whose event left it out for being large (`agent_approval_input`). Read-only; refused once the
	 * call is answered. The prompt shows it before it enables Allow.
	 */
	async approvalInput(paneKey: string, req: string): Promise<unknown> {
		if (!this.selected) throw new Error("no crewmate selected");
		const r = await hostCall<{ tool_input: unknown }>("agent_approval_input", {
			...hostArgs(this.selected.hostKey),
			pane: paneKey,
			req,
		});
		return r.tool_input;
	}

	/**
	 * An approval answered by voice: only the transcript goes to hostd, whose rules decide (`agent_approve_voice`).
	 * The reply is its verdict; this store never turns words into an `allow`.
	 */
	async approveVoice(paneKey: string, req: string, transcript: string, lang: "en" | "pt"): Promise<unknown> {
		if (!this.selected) return { verdict: "unclear" };
		const reply = await hostCall("agent_approve_voice", {
			...hostArgs(this.selected.hostKey),
			pane: paneKey,
			req,
			transcript,
			lang,
		});
		this.scheduleRefresh(this.selected.hostKey, 500);
		return reply;
	}

	// ─── selection ────────────────────────────────────────────────────────────

	async select(hostKey: string, crewmateId: string): Promise<void> {
		const entry = this.servers.find((h) => h.key === hostKey);
		const moved = this.selected?.hostKey !== hostKey || this.selected.crewmateId !== crewmateId;
		// The conversation being left is kept as it is now (pushes included), for the next time it opens.
		if (moved && this.selected) this.#cacheTasks(this.selected.hostKey, this.selected.crewmateId, this.tasks);
		this.selected = entry ? { hostKey, crewmateId, hostName: entry.name } : null;
		if (moved) this.tasksError = "";
		if (this.selected) saveLastOpen(localStorage, this.selected);
		// What was read before this visit: the "New" divider marks what came after it, as the chat was when opened.
		const seen = this.#lastSeen.get(crewmateKey(hostKey, crewmateId)) ?? 0;
		// The previous crewmate's tasks never show under the new name: its own last-read conversation shows at once
		// (hostd's answer replaces it), and one never read starts empty while it loads.
		if (moved) {
			this.tasks = this.#taskCache.get(crewmateKey(hostKey, crewmateId)) ?? [];
			this.unreadMark = null;
		}
		if (this.selected) await this.loadTasks();
		const now = this.selected;
		if (now?.hostKey === hostKey && now.crewmateId === crewmateId) {
			if (moved)
				this.unreadMark = { seen, upTo: Math.max(0, ...this.tasks.map((t) => t.finished_at ?? t.ts)) };
			this.markRead(hostKey, crewmateId);
		}
	}

	#restored = false;

	/** Close the open conversation: back to the crew's start, also after a restart. */
	deselect(): void {
		const open = this.selected;
		if (!open) return;
		this.#cacheTasks(open.hostKey, open.crewmateId, this.tasks);
		this.#restored = true;
		this.selected = null;
		this.tasks = [];
		this.tasksError = "";
		this.unreadMark = null;
		forgetLastOpen(localStorage);
	}

	/**
	 * Open the crewmate that was open when the app last ran, once the servers answered and while it still exists. A person's
	 * own choice (or an earlier restore) is never replaced.
	 */
	async restoreSelection(): Promise<void> {
		if (this.#restored || this.selected) return;
		const last = loadLastOpen(localStorage);
		if (!last) {
			this.#restored = true;
			return;
		}
		const exists = this.servers
			.find((h) => h.key === last.hostKey)
			?.crewmates.some((c) => c.id === last.crewmateId);
		if (exists) {
			this.#restored = true;
			await this.select(last.hostKey, last.crewmateId);
		} else if (this.settled && this.servers.every((h) => this.connOf(h) === "ok")) {
			// Every server answered and it is not there (deleted meanwhile): nothing to wait for.
			this.#restored = true;
		}
	}

	/** The open crewmate, with the state of its loaded tasks applied (an older crew server hides a parked task). */
	get selectedCrewmate(): Crewmate | undefined {
		if (!this.selected) return undefined;
		const c = this.servers
			.find((h) => h.key === this.selected!.hostKey)
			?.crewmates.find((b) => b.id === this.selected!.crewmateId);
		return c && withSettledTask(withParkedTask(c, this.tasks), this.tasks);
	}

	/** All crewmates across all hosts, flat. */
	get allCrewmates(): Array<{ hostKey: string; hostName: string; crewmate: Crewmate }> {
		return this.servers.flatMap((h) =>
			h.crewmates.map((crewmate) => ({ hostKey: h.key, hostName: h.name, crewmate })),
		);
	}

	/** The crew as the sidebar, the deck, ⌘1…⌘9 and the first mate see it: archived crewmates are kept apart (`archivedCrewmates`). */
	get activeCrewmates(): Array<{ hostKey: string; hostName: string; crewmate: Crewmate }> {
		return this.allCrewmates.filter((e) => this.statusOf(e.hostKey, e.crewmate) !== "archived");
	}

	/** Archived crewmates: out of the list and the shortcuts, found in the sidebar's collapsed "Archived" section. */
	get archivedCrewmates(): Array<{ hostKey: string; hostName: string; crewmate: Crewmate }> {
		return this.allCrewmates.filter((e) => this.statusOf(e.hostKey, e.crewmate) === "archived");
	}

	/**
	 * What waits for the person, one number wherever it is shown: what the Needs you view lists (a blocked pull request
	 * with nothing ready aside), and for a server that keeps no such list, its crewmates that need you.
	 */
	get waitingCount(): number {
		const unlisted = new Set(this.servers.filter((h) => !h.runCap).map((h) => h.key));
		return (
			this.attentionEntries.filter((x) => x.entry.ready !== 0).length +
			this.allCrewmates.filter((b) => b.crewmate.state === "needs_you" && unlisted.has(b.hostKey)).length
		);
	}

	/** Returns true when a crewmate has tasks newer than last seen. */
	hasUnread(hostKey: string, crewmateId: string): boolean {
		const crewmate = this.servers.find((h) => h.key === hostKey)?.crewmates.find((b) => b.id === crewmateId);
		return isUnread(lastActivity(crewmate?.last), this.#lastSeen.get(crewmateKey(hostKey, crewmateId)));
	}

	/** Call when the user opens a crewmate. Marks all current tasks as seen. */
	markRead(hostKey: string, crewmateId: string): void {
		const crewmate = this.servers.find((h) => h.key === hostKey)?.crewmates.find((b) => b.id === crewmateId);
		const ts = lastActivity(crewmate?.last) ?? Date.now();
		this.#lastSeen.set(crewmateKey(hostKey, crewmateId), ts);
		saveSeen(localStorage, hostKey, crewmateId, ts);
	}

	/** What was unread when the open chat was opened, for its "New" divider (`unreadDividerIndex`); fixed for the visit. */
	unreadMark = $state<UnreadMark | null>(null);
	/** Whether the last refresh for a host succeeded. */
	serverOk(hostKey: string): boolean {
		return this.servers.find((h) => h.key === hostKey)?.ok ?? false;
	}

	/** What `h` is doing from here; an entry made by hand without `conn` is read from `ok`. */
	connOf(h: Pick<ServerEntry, "ok" | "conn">): ServerConn {
		return h.conn ?? (h.ok ? "ok" : "unreachable");
	}

	/** Every server answered its first read (well or not): until then the workspace shows it is connecting, never an empty crew. */
	get settled(): boolean {
		return this.servers.every((h) => this.connOf(h) !== "loading");
	}
	// ─── internal ─────────────────────────────────────────────────────────────

	async refreshHost(key: string): Promise<void> {
		if (!this.servers.some((h) => h.key === key)) return;
		// Reads of one server can overlap (a retry, a push, the first read still waiting on its tunnel): only the newest
		// one may write, or an older failure landing late brings the "can't reach" row back over a server that answered.
		const seq = (this.#readSeq.get(key) ?? 0) + 1;
		this.#readSeq.set(key, seq);
		let list: { crewmates: Crewmate[]; paused?: boolean };
		try {
			list = parseCrewList(
				await hostCall<{ crewmates: Crewmate[]; paused?: boolean }>("crewmate_list", hostArgs(key)),
			);
		} catch (e) {
			if (this.#readSeq.get(key) !== seq) return;
			const idx = this.servers.findIndex((h) => h.key === key);
			if (idx < 0) return;
			// Keep the crewmates we last saw: a crew server that restarted (redeploy, reboot) must not make the crew vanish
			// from the sidebar; say why instead, and it is read again by itself until it answers.
			// The capabilities are read again once it is back: it may have been upgraded meanwhile.
			this.servers[idx] = {
				...this.servers[idx],
				ok: false,
				error: errText(e),
				crewOff: (e as { code?: unknown } | null)?.code === "hostd.part_off",
				statusCap: undefined,
				approvalRecordsCap: undefined,
				startGateCap: undefined,
				runCap: undefined,
				capabilitiesCap: undefined,
				streamCap: undefined,
				syncCap: undefined,
				recruitTurnCap: undefined,
				triggerRunCap: undefined,
				auditChainCap: undefined,
				sessionCap: undefined,
				sessionSubjectCap: undefined,
				firstMateCap: undefined,
				sideCap: undefined,
				filesCap: undefined,
			};
			// A server still connecting (its tunnel is coming up) or restarting says "try again in a few seconds": do it.
			const attempt = this.#failures.get(key) ?? 0;
			const updating = this.#updates.has(key);
			// An announced restart is not a failure to back off from.
			this.#failures.set(key, updating ? 0 : attempt + 1);
			const delay = updating ? UPDATE_POLL_MS : retryDelayMs(attempt);
			this.servers[idx] = {
				...this.servers[idx],
				// Read off the error, not `instanceof HostError`: importing `#lib/hostMessages.ts` here would put every
				// hostd message into the startup bundle (they load lazily, `hostMessagesLoad`).
				conn: updating
					? "updating"
					: (e as { code?: unknown } | null)?.code === "hostd.remote_connecting"
						? "connecting"
						: "unreachable",
				retryAt: Date.now() + delay,
			};
			this.scheduleRefresh(key, delay);
			return;
		}
		// The daemon that announced still answers while it goes down: it is over when `info` no longer says it.
		if (this.#updates.has(key)) {
			const info = await hostCall<{ upgrading?: unknown }>("info", hostArgs(key)).catch(() => undefined);
			if (this.#readSeq.get(key) !== seq) return;
			if (!info || info.upgrading) this.scheduleRefresh(key, UPDATE_POLL_MS);
			else this.#endUpdate(key);
		}
		this.#failures.delete(key);
		const idx = this.servers.findIndex((h) => h.key === key);
		if (idx < 0) return;
		const { crewmates, paused } = list;
		// Back after a failure (a restart, maybe an upgrade): what the server can do is asked again.
		if (!this.servers[idx].ok) this.#groupReaders.get(key)?.reset();
		// What ended while the server could not be reached was not seen ending: only a live baseline reacts.
		if (this.servers[idx].ok) crewLife.observe(key, this.servers[idx].crewmates, crewmates);
		this.servers[idx] = {
			...this.servers[idx],
			crewmates,
			paused,
			ok: true,
			conn: this.#updates.has(key) ? "updating" : "ok",
			error: undefined,
			retryAt: undefined,
		};
		if (!this.servers[idx].policy) void this.loadPolicy(key);
		if (this.servers[idx].statusCap === undefined) void this.loadStatusCap(key);
		void this.loadGroups(key);
		if (this.servers[idx].auditChainCap) void this.checkAuditChain(key);
	}

	/** The servers that announced an update: the end of their window, and who waits for them to be back. */
	#updates = new Map<string, { timer: TimerHandle; waiting: (() => void)[] }>();

	/** `key` said it is being updated and has `waitS` seconds left to come back before it is out of reach. */
	#markUpdating(key: string, waitS: number): void {
		if (!key || !(waitS > 0) || this.#updates.has(key) || !this.servers.some((h) => h.key === key)) return;
		const timer = setTimeout(() => {
			this.#endUpdate(key);
			// It did not come back: what every other server that does not answer says.
			if (this.servers.find((h) => h.key === key)?.ok === false)
				this.#patchServer(key, { conn: "unreachable" });
			void this.refreshHost(key);
		}, waitS * 1000);
		this.#updates.set(key, { timer, waiting: [] });
		this.#patchServer(key, { conn: "updating" });
		this.scheduleRefresh(key, UPDATE_POLL_MS);
	}

	#endUpdate(key: string): void {
		const u = this.#updates.get(key);
		if (!u) return;
		clearTimeout(u.timer);
		this.#updates.delete(key);
		for (const go of u.waiting) go();
	}

	/** Resolves when `key` is not being updated: back, or past its window (then what is sent to it fails as usual). */
	whenUpdated(key: string): Promise<void> | undefined {
		const u = this.#updates.get(key);
		// Nothing to wait for is no promise: a send to any other server starts at once, not a tick later.
		return u && new Promise((go) => u.waiting.push(go));
	}

	/** The newest read of each server (`refreshHost`), and how many failed in a row, for the retry delay. */
	#readSeq = new Map<string, number>();
	#failures = new Map<string, number>();

	/** Whether the server has crewmate statuses (`info.caps`); an unreadable `info` leaves it unknown, read again next refresh. */
	private async loadStatusCap(key: string): Promise<void> {
		let statusCap: boolean;
		let approvalRecordsCap: boolean;
		let startGateCap: boolean;
		let runCap: boolean;
		let capabilitiesCap: boolean;
		let streamCap: boolean;
		let syncCap: boolean;
		let recruitTurnCap: boolean;
		let triggerRunCap: boolean;
		let auditChainCap: boolean;
		let sessionCap: boolean;
		let sessionSubjectCap: boolean;
		let firstMateCap: boolean;
		let sideCap: boolean;
		let filesCap: boolean;
		let prsCap: boolean;
		let version: string | undefined;
		try {
			const info = await hostCall<{ caps?: unknown; upgrading?: { wait_s?: number } }>("info", hostArgs(key));
			const { caps } = info;
			// Opened in the middle of an update: the push went by before this desktop connected.
			this.#markUpdating(key, info.upgrading?.wait_s ?? 0);
			version = serverVersionOf(info) ?? undefined;
			statusCap = hasStatusCap(caps);
			approvalRecordsCap = hasApprovalRecordsCap(caps);
			startGateCap = hasStartGate(caps);
			runCap = hasRunEvents(caps);
			capabilitiesCap = hasCapabilities(caps);
			streamCap = hasStream(caps);
			syncCap = hasSync(caps);
			recruitTurnCap = hasRecruitTurn(caps);
			triggerRunCap = hasTriggerRun(caps);
			auditChainCap = Array.isArray(caps) && caps.includes("crew_audit_chain");
			sessionCap = Array.isArray(caps) && caps.includes("crew_session");
			sessionSubjectCap = Array.isArray(caps) && caps.includes("crew_session_subject");
			firstMateCap = Array.isArray(caps) && caps.includes("first_mate");
			sideCap = Array.isArray(caps) && caps.includes("crew_side_answer");
			filesCap = Array.isArray(caps) && caps.includes("crew_files");
			prsCap = Array.isArray(caps) && caps.includes("crew_prs");
		} catch {
			return;
		}
		const idx = this.servers.findIndex((h) => h.key === key);
		if (idx < 0) return;
		this.servers[idx] = {
			...this.servers[idx],
			statusCap,
			approvalRecordsCap,
			startGateCap,
			runCap,
			capabilitiesCap,
			streamCap,
			syncCap,
			recruitTurnCap,
			triggerRunCap,
			auditChainCap,
			sessionCap,
			sessionSubjectCap,
			firstMateCap,
			sideCap,
			filesCap,
			prsCap,
			version,
		};
		if (runCap) void this.loadAttention(key);
		// Back after a restart or a failure with a cursor: ask what changed. The first time: take one, then read.
		if (syncCap) void (this.servers[idx].syncCursor === undefined ? this.startSync(key) : this.pullSync(key));
		if (auditChainCap) void this.checkAuditChain(key);
	}

	/** Read a server's crew groups (`group_list`) when it has them; a failure keeps the last list. */
	private async loadGroups(key: string): Promise<void> {
		let reader = this.#groupReaders.get(key);
		if (!reader) this.#groupReaders.set(key, (reader = new GroupsReader()));
		try {
			const groups = await reader.read(
				() => hostCall<unknown>("info", hostArgs(key)),
				() => hostCall<unknown>("group_list", hostArgs(key)),
			);
			if (groups) {
				this.#patchServer(key, {
					groups,
					groupStatusCap: reader.statusCap,
					groupConfigCap: reader.configCap,
					orgCap: reader.orgCap,
				});
			}
		} catch {
			/* the crewmate list says whether the server is reachable */
		}
	}

	#groupReaders = new Map<string, GroupsReader>();

	#patchServer(key: string, patch: Partial<ServerEntry>) {
		const idx = this.servers.findIndex((h) => h.key === key);
		if (idx >= 0) this.servers[idx] = { ...this.servers[idx], ...patch };
	}

	/** Read one server again now, as a person asked: the failures count starts over and `retrying` tells the button. */
	async retryServer(key: string): Promise<void> {
		this.#failures.delete(key);
		this.#patchServer(key, { retrying: true });
		try {
			await this.refreshHost(key);
		} finally {
			this.#patchServer(key, { retrying: false });
		}
	}

	/** Re-read every crew server that failed last time (window focus, the network back). */
	async retryFailed(): Promise<void> {
		await Promise.all(this.servers.filter((h) => !h.ok).map((h) => this.retryServer(h.key)));
	}

	private scheduleRefresh(key: string, delayMs: number) {
		const mapKey = key || "local";
		clearTimeout(this.refreshTimers.get(mapKey));
		const t = setTimeout(() => {
			this.refreshTimers.delete(mapKey);
			void this.refreshHost(key);
		}, delayMs);
		this.refreshTimers.set(mapKey, t);
	}

	/**
	 * A system notification for a crewmate's event, under the same Settings → Notifications as agent status: off, and
	 * "only when away", are honoured, and the chat being looked at is never announced. One sound per event: the system one
	 * only when the Crew chime (Settings) is not the one that plays it.
	 */
	#agents: typeof import("#lib/stores/agents.svelte.ts").agents | undefined;
	/** The words of a notification: not part of what loads at startup. */
	#notify: typeof import("#lib/crew/notify.ts") | undefined;

	private async notifyOwner(
		words: (notify: typeof import("#lib/crew/notify.ts")) => CrewNotice | null,
		crewmateId: string | undefined,
	): Promise<void> {
		// What the person is looking at is decided now, not after the store loads.
		const windowFocused = typeof document !== "undefined" && document.hasFocus();
		const tabVisible = this.watching(crewmateId);
		const notify = (this.#notify ??= await import("#lib/crew/notify.ts"));
		const note = words(notify);
		if (!note) return;
		// The agents store holds the notification settings and pulls in the whole workspace: loaded once, then read as is.
		const agents = (this.#agents ??= (await import("#lib/stores/agents.svelte.ts")).agents);
		if (!shouldNotify(agents.notify, { windowFocused, tabVisible })) return;
		const sound = notify.noticeSound(agents.notify.sound, crewSounds.pref, note.kind);
		await invoke("agent_notify", { title: note.title, body: note.body, sound }).catch(() => {});
	}

	private async onHostEvent(payload: {
		ev: string;
		paused?: boolean;
		crewmate_id?: string;
		task?: Pick<CrewmateTask, "id" | "state" | "result" | "error" | "outcome" | "ended_because">;
		pane_key?: string;
		tool_name?: string;
		req?: string;
		decision?: string;
		answered_by?: unknown;
		people?: unknown;
		host?: string;
		wait_s?: number;
	}) {
		if (payload.ev === "hostd_upgrading") {
			this.#markUpdating(payload.host ?? "", payload.wait_s ?? 0);
			return;
		}
		if (payload.ev === "hostd_health") return this.#catchUp(payload.host);
		// A call another person answered first: its card stays, resolved, with their name (`answered_by`, #1315).
		// The reading of it loads with the thread, not at startup.
		if (payload.ev === "agent_approval_done" && payload.answered_by) {
			const other = (await import("#lib/crew/chat/answeredBy.ts")).answeredByOther(payload);
			if (other) this.settledBy = { ...this.settledBy, [other.req]: other.answer };
		}
		// Who has a crewmate's chat open or is typing in it (`crew_presence`, #1316). Loaded with the chat, not at startup.
		if (payload.ev === "crew_presence") {
			const { parsePresencePush } = await import("#lib/crew/chat/presence.ts");
			const push = parsePresencePush(payload);
			if (push)
				(await import("#lib/crew/chat/presence.svelte.ts")).roomPresence.set(push.crewmateId, push.people);
			return;
		}
		if (payload.ev === "crew_run") {
			await this.onRun(payload);
			return;
		}
		if (payload.ev === "crew_text") {
			await this.onText(payload);
			return;
		}
		if (payload.ev === "crew_resync") {
			// This desktop was cut off (its queue was full): ask every server that keeps a cursor what changed.
			for (const h of this.servers) if (this.syncing(h.key)) void this.pullSync(h.key);
			return;
		}
		if (parseAttentionPush(payload) !== null) {
			// Like every crew event it names no server: read the lists again.
			void this.loadAttention();
			return;
		}
		if (payload.ev === "crewmate_task") {
			const { crewmate_id: crewmateId, task } = payload;
			if (task) {
				const entry = this.allCrewmates.find((b) => b.crewmate.id === crewmateId);
				const name = entry?.crewmate.name;
				if (task.state === "done" || task.state === "failed") {
					void this.notifyOwner((n) => n.taskNotification(name, task), crewmateId);
				}
				if (task.state === "done" && task.outcome !== "quiet") {
					crewSounds.announce({ kind: "done", key: `${task.id}:done`, watching: this.watching(crewmateId) });
				}
			}
			const ownerKey = this.allCrewmates.find((b) => b.crewmate.id === crewmateId)?.hostKey ?? "";
			// A server that keeps a cursor says what changed: the crewmate's row and the changed task, not every crewmate
			// and every task again for each step.
			if (this.syncing(ownerKey)) {
				void this.pullSync(ownerKey);
				return;
			}
			this.scheduleRefresh(ownerKey, 200);
			if (this.selected?.crewmateId === crewmateId) void this.loadTasks();
			if (this.boardOpen && crewmateId) void this.refreshCrewmateBoardTasks(crewmateId);
			return;
		}

		if (payload.ev === "capability_changed") {
			// The registry or a grants file changed: the screens that show it read it again.
			this.capabilitiesRev += 1;
			return;
		}
		if (payload.ev === "knowledge_changed") {
			// A record was added, decided or retracted (an agent, this client or another): the open card reads again.
			this.knowledgeRevision++;
			return;
		}
		if (payload.ev === "crew_plan_usage") {
			this.planRevision++;
			return;
		}
		if (payload.ev === "group_changed") {
			// Like every crew event it names no server: re-read them all.
			void Promise.all(this.servers.map((h) => this.refreshHost(h.key)));
			return;
		}
		if (pausedFromEvent(payload) !== null) {
			// The event carries no server key (like every crew event): re-read them all, the lists are authoritative.
			void Promise.all(this.servers.map((h) => this.refreshHost(h.key)));
			return;
		}

		if (payload.ev === "crewmate_updated") {
			// Crewmate self-updated via set_profile (e.g. engine onboarding changed name/look), or its permission mode was
			// switched from a phone, Telegram or here: the list carries the new `mode`.
			const ownerKey = this.allCrewmates.find((b) => b.crewmate.id === payload.crewmate_id)?.hostKey ?? "";
			this.scheduleRefresh(ownerKey, 100);
			// Taking Bypass off the crew updates its crewmates too: the policy that says so is read again.
			void this.loadPolicy(ownerKey);
			if (this.selected?.crewmateId === payload.crewmate_id) void this.loadTasks();
			return;
		}

		if (payload.ev === "agent_approval" && payload.pane_key?.startsWith("crew:")) {
			const crewmateId = payload.pane_key.split(":")[1];
			const entry = this.allCrewmates.find((b) => b.crewmate.id === crewmateId);
			const tool = payload.tool_name;
			void this.notifyOwner((n) => n.approvalNotification(entry?.crewmate.name, tool), crewmateId);
			this.scheduleRefresh(entry?.hostKey ?? "", 200);
		}
	}
}

export const crew = new CrewStore();
// The sidebar's badge and ⌘K read these, not the store (`crewWaiting.svelte.ts`).
$effect.root(() => {
	$effect(() => {
		crewWaiting.count = crew.waitingCount;
	});
	$effect(() => {
		const any = crew.activeCrewmates.length > 0;
		if (any || crew.settled) keepCrewAny(any);
	});
	$effect(() => {
		const asks = crew.attentionEntries;
		crewWaiting.mates = crew.activeCrewmates.map(({ hostKey, crewmate }) => ({
			since: asks.find((x) => x.hostKey === hostKey && x.entry.crewmateId === crewmate.id)?.entry.since,
			hostKey,
			id: crewmate.id,
			name: crewmate.name,
			role: crewmate.role,
			look: crewmate.look,
			rank: crewmate.state === "needs_you" ? 0 : crewmate.state === "working" ? 1 : 2,
		}));
	});
});
