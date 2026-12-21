/**
 * Form state of the add / edit automation dialog: the fields of every trigger kind, loading them from an existing
 * trigger, and building the wire `Trigger` back. The dialog and its field components only bind to this.
 */
import type { GithubFilter, MissedPolicy, SessionMode, Trigger, TriggerKind } from "#lib/crew.ts";
import {
	cronFromSchedule,
	describeTrigger,
	intervalFromSecs,
	intervalToSecs,
	scheduleFromCron,
	type IntervalUnit,
} from "#lib/crew/automations.ts";

const WEEKDAYS = [1, 2, 3, 4, 5];

/** A GitHub login as hostd takes it (`github_events::valid_handle`): letters, digits and hyphens, 1 to 39 characters. */
const LOGIN = /^[A-Za-z0-9-]{1,39}$/;

/** The field of the chosen kind that is missing or wrong: the dialog says so under it. */
export type FormProblem =
	| "schedule"
	| "interval"
	| "repo"
	| "events"
	| "assignee"
	| "filters"
	| "follow_days"
	| "path"
	| "crewmate"
	| "service";

/** The fields a filter rule can test and the operators each takes (`triggers/github_filter.rs`, which refuses any other). */
export const FILTER_FIELDS: Record<string, string[]> = {
	labels: ["any_of", "none_of"],
	author: ["is_one_of", "none_of"],
	title: ["contains", "starts_with"],
	draft: ["is"],
	head_branch: ["starts_with", "is_one_of"],
	base_branch: ["is_one_of", "starts_with"],
	workflow: ["is_one_of", "none_of"],
	conclusion: ["is_one_of", "none_of"],
	environment: ["is_one_of", "none_of"],
	state: ["is_one_of", "none_of"],
};

/** The rules only one event has a subject for: the editor offers them while that event is ticked (or a rule already uses them). */
export const EVENT_FILTER_FIELDS: Record<string, string> = {
	workflow: "workflow_run",
	conclusion: "workflow_run",
	environment: "deployment_status",
	state: "deployment_status",
};

/** A rule as typed: `value` is one text, the alternatives separated by commas. */
export type FilterRow = { field: string; op: string; value: string };

/** The alternatives of a typed value: split on commas, trimmed, empty ones dropped. */
export function filterValues(text: string): string[] {
	return text
		.split(",")
		.map((v) => v.trim())
		.filter(Boolean);
}

/** The optional limits of an automation (#690): the fields of the wire `Trigger` that are not its kind. */
export type Limits = {
	cooldown_s: number | null;
	max_per_hour: number | null;
	max_queued: number | null;
	missed: MissedPolicy | null;
	quiet_ok: boolean;
	read_only: boolean;
	/** `false` when nobody answers this automation's tasks; `null` (the default) when its agent may ask. */
	actions: false | null;
	/** Minutes a card of its tasks waits before it expires; `null`: the default, `0`: no limit of its own. */
	card_timeout_minutes: number | null;
};

export class AutomationForm {
	kind = $state<TriggerKind>("schedule");
	prompt = $state("");

	scheduleDays = $state<number[]>([...WEEKDAYS]);
	scheduleHour = $state(9);
	scheduleMinute = $state(0);
	customCronMode = $state(false);
	customCron = $state("");

	intervalValue = $state<number | null>(30);
	intervalUnit = $state<IntervalUnit>("minutes");

	githubRepo = $state("");
	githubEvents = $state<Set<string>>(new Set());
	/** The login `issue_assigned` waits for (hostd refuses that event without it). */
	githubAssignee = $state("");
	/** The rules of the GitHub automation, as typed. A rule of a field this build does not know is kept in `githubExtra`. */
	githubFilters = $state<FilterRow[]>([]);
	/** For `issue_comment`: days a finished task's issue or PR keeps starting tasks (`null`: empty, the server's 7). */
	githubFollowDays = $state<number | null>(null);
	/** The loaded GitHub automation's other fields, handed back untouched by `toKind`. */
	githubExtra: Record<string, unknown> = {};

	filePath = $state("");
	fileGlob = $state("");

	/** The id of the crewmate the chain follows (hostd matches ids only). */
	crewmateChainFrom = $state("");
	/** The ids of the crewmates of the server that can be followed (the dialog sets them). */
	crewmateIds = $state<string[]>([]);
	crewmateChainOn = $state<"done" | "failed">("done");

	serviceProjectDir = $state("");
	serviceName = $state("");
	serviceOn = $state<"failed" | "recovered">("failed");

	webhookToken = $state("");

	/** Wait between runs, as typed (`null`: empty, no cooldown). */
	cooldownValue = $state<number | null>(null);
	cooldownUnit = $state<IntervalUnit>("minutes");
	/** The cooldown the automation was loaded with, in seconds, and what the fields showed for it. */
	private cooldownLoaded: { secs: number; value: number | null; unit: IntervalUnit } | null = null;
	/** The hourly cap, as typed (`null`: empty, no cap). */
	maxPerHour = $state<number | null>(null);
	/** The most runs of this automation that wait in the queue, as typed (`null`: empty, the default of its kind). */
	maxQueued = $state<number | null>(null);
	missed = $state<MissedPolicy>("run_once");
	quietOk = $state(false);
	readOnly = $state(false);
	/** `""`: as its crewmate. `continue`: resume the automation's last task's conversation; `fresh`: a new one each time (#1063). */
	session = $state<"" | SessionMode>("");
	/** May the agent of this automation ask a person (cards, questions)? Off: hostd tells it nobody answers. */
	agentMayAsk = $state(true);
	/** Minutes a card of its tasks waits, as typed (`null`: empty, the default of 30; `0`: no limit of its own). */
	cardTimeout = $state<number | null>(null);

	/** The token of the webhook kind: the one it was loaded with, else a fresh one made when the kind is chosen. */
	ensureWebhookToken() {
		if (!this.webhookToken) this.webhookToken = crypto.randomUUID().replace(/-/g, "").slice(0, 24);
		return this.webhookToken;
	}

	/** Cron of the schedule kind: the typed one in custom mode, else built from days + time. */
	readonly scheduleCron = $derived(
		this.customCronMode
			? this.customCron
			: cronFromSchedule({ days: this.scheduleDays, hour: this.scheduleHour, minute: this.scheduleMinute }),
	);

	/** The schedule in words ("Every weekday at 9:00 AM"), shown live under the builder. */
	liveSentence(tz?: string): string {
		return this.kind === "schedule" && this.scheduleCron
			? describeTrigger({ type: "schedule", cron: this.scheduleCron }, tz)
			: "";
	}

	/** A limit that is typed is a whole number of at least 1 (empty: none). */
	get limitsValid(): boolean {
		const ok = (n: number | null) => n === null || (Number.isInteger(n) && n >= 1);
		return (this.cooldownUntouched || ok(this.cooldownValue)) && ok(this.maxPerHour) && ok(this.maxQueued);
	}

	/**
	 * How many runs of this automation hostd lets wait when `maxQueued` is empty: one for a schedule, an interval and an
	 * after-crewmate chain (a round that finds the last one still waiting adds nothing), none (`null`) for the kinds whose
	 * every event is its own, and for a schedule or interval that runs `catch_up`, which asks for every occurrence.
	 */
	get defaultQueued(): number | null {
		if (this.kind === "crewmate") return 1;
		if (this.hasMissedPolicy) return this.missed === "catch_up" ? null : 1;
		return null;
	}

	/** The cooldown still shows what it was loaded with (so it goes back as it was, whatever the fields can say). */
	private get cooldownUntouched(): boolean {
		const l = this.cooldownLoaded;
		return !!l && this.cooldownValue === l.value && this.cooldownUnit === l.unit;
	}

	/** Whether the missed-run policy means anything for the chosen kind (a schedule or an interval). */
	get hasMissedPolicy(): boolean {
		return this.kind === "schedule" || this.kind === "interval";
	}

	/** The fields a rule can test now: the ones of an event that is not ticked are left out, unless a rule already has one. */
	filterFieldsFor(current?: string): string[] {
		return Object.keys(FILTER_FIELDS).filter((f) => {
			const ev = EVENT_FILTER_FIELDS[f];
			return (
				!ev || f === current || this.githubEvents.has(ev) || this.githubFilters.some((r) => r.field === f)
			);
		});
	}

	/** Whether a rule of `field` is typed (the default of `conclusion` and `state` holds while none is). */
	hasFilter(field: string): boolean {
		return this.githubFilters.some((r) => r.field === field);
	}

	/** A new rule starts on what the ticked events are about: the workflow of a run, the environment of a deploy. */
	addFilter() {
		const field =
			(this.githubEvents.has("workflow_run") && !this.hasFilter("workflow") && "workflow") ||
			(this.githubEvents.has("deployment_status") && !this.hasFilter("environment") && "environment") ||
			"labels";
		this.githubFilters = [...this.githubFilters, { field, op: FILTER_FIELDS[field][0], value: "" }];
	}

	removeFilter(i: number) {
		this.githubFilters = this.githubFilters.filter((_, j) => j !== i);
	}

	/** Change a rule's field: its operator goes back to the first one the new field takes. */
	setFilterField(i: number, field: string) {
		this.githubFilters = this.githubFilters.map((r, j) =>
			j === i ? { field, op: FILTER_FIELDS[field][0], value: field === "draft" ? "false" : r.value } : r,
		);
	}

	/** Every rule has a value, and a draft rule is `true` or `false` (hostd refuses anything else). */
	private get filtersValid(): boolean {
		return this.githubFilters.every((r) => {
			const v = filterValues(r.value);
			return r.field === "draft" ? v.length === 1 && (v[0] === "true" || v[0] === "false") : v.length > 0;
		});
	}

	/** Empty (the server's 7 days) or a whole number of days up to a year, which hostd refuses beyond. */
	private get followDaysValid(): boolean {
		const d = this.githubFollowDays;
		return d === null || (Number.isInteger(d) && d >= 0 && d <= 365);
	}

	/** The assignee as hostd will get it: no `@`, no spaces around. */
	private get assignee(): string {
		return this.githubAssignee.trim().replace(/^@/, "");
	}

	/**
	 * The field of the chosen kind that hostd would refuse (`validate` in crates/atlas-host/src/crew/triggers/mod.rs): a
	 * file automation needs its path, a GitHub one a repository, an event and, for `issue_assigned`, an assignee, a chain
	 * the id of a crewmate. `null` when the kind's fields are fine.
	 */
	get problem(): FormProblem | null {
		switch (this.kind) {
			case "schedule":
				return this.scheduleCron ? null : "schedule";
			case "interval":
				return (this.intervalValue ?? 0) >= 1 ? null : "interval";
			case "github":
				if (!this.githubRepo.trim()) return "repo";
				if (this.githubEvents.size === 0) return "events";
				if (this.githubEvents.has("issue_assigned") && !LOGIN.test(this.assignee)) return "assignee";
				if (!this.filtersValid) return "filters";
				if (this.githubEvents.has("issue_comment") && !this.followDaysValid) return "follow_days";
				return null;
			case "file":
				return this.filePath.trim() ? null : "path";
			case "crewmate":
				return this.crewmateIds.includes(this.crewmateChainFrom) ? null : "crewmate";
			case "service":
				return this.serviceName.trim() ? null : "service";
			case "webhook":
				return null;
		}
	}

	/** True when the fields of the chosen kind (plus the prompt) are enough to save. */
	get valid(): boolean {
		return !!this.prompt.trim() && this.limitsValid && this.problem === null;
	}

	/**
	 * The crewmates a chain can follow. An automation saved by name before (hostd only ever matched ids, so it never
	 * fired) is turned into the id of the crewmate of that name.
	 */
	useCrewmates(list: Array<{ id: string; name: string }>) {
		this.crewmateIds = list.map((c) => c.id);
		const from = this.crewmateChainFrom.trim();
		if (!from || this.crewmateIds.includes(from)) return;
		const byName = list.find((c) => c.name.toLowerCase() === from.toLowerCase());
		if (byName) this.crewmateChainFrom = byName.id;
	}

	toggleDay(d: number) {
		this.scheduleDays = this.scheduleDays.includes(d)
			? this.scheduleDays.length > 1
				? this.scheduleDays.filter((x) => x !== d)
				: this.scheduleDays
			: [...this.scheduleDays, d];
	}

	toggleGithubEvent(ev: string, on: boolean) {
		const s = new Set(this.githubEvents);
		if (on) s.add(ev);
		else s.delete(ev);
		this.githubEvents = s;
	}

	/** Blank form (a new automation), or the fields of `trigger` when editing. */
	load(trigger: Trigger | null) {
		this.reset();
		if (!trigger) return;
		this.kind = trigger.kind.type as TriggerKind;
		this.prompt = trigger.prompt;
		if (trigger.cooldown_s) {
			const { value, unit } = intervalFromSecs(trigger.cooldown_s);
			this.cooldownValue = value;
			this.cooldownUnit = unit;
			this.cooldownLoaded = { secs: trigger.cooldown_s, value, unit };
		}
		this.maxPerHour = trigger.max_per_hour ?? null;
		this.maxQueued = trigger.max_queued ?? null;
		this.missed = trigger.missed ?? "run_once";
		this.quietOk = trigger.quiet_ok ?? false;
		this.readOnly = trigger.read_only ?? false;
		this.session = trigger.session ?? "";
		this.agentMayAsk = trigger.actions !== false;
		this.cardTimeout = trigger.card_timeout_minutes ?? null;
		const k = trigger.kind;
		if (k.type === "schedule") {
			const spec = scheduleFromCron(k.cron);
			this.customCron = k.cron;
			if (spec) {
				this.scheduleDays = spec.days;
				this.scheduleHour = spec.hour;
				this.scheduleMinute = spec.minute;
			} else {
				this.customCronMode = true;
			}
		} else if (k.type === "interval") {
			const { value, unit } = intervalFromSecs(k.every_secs);
			this.intervalValue = value;
			this.intervalUnit = unit;
		} else if (k.type === "github") {
			this.githubRepo = k.repo;
			this.githubEvents = new Set(k.events);
			this.githubAssignee = typeof k.assignee === "string" ? k.assignee : "";
			// Fields the form has no control for (authors, allow_auto, handle, ...): saving the edit
			// replaces the whole automation, so dropping them here would reset them on the server.
			const { type: _t, repo: _r, events: _e, assignee: _a, filters, follow_days, ...extra } = k;
			this.githubFollowDays = follow_days ?? null;
			this.githubFilters = (filters ?? []).map((f: GithubFilter) => ({
				field: f.field,
				op: f.op,
				value: ([] as string[]).concat(f.value).join(", "),
			}));
			this.githubExtra = extra;
		} else if (k.type === "file") {
			this.filePath = k.path;
			this.fileGlob = k.glob ?? "";
		} else if (k.type === "crewmate") {
			this.crewmateChainFrom = k.from_crewmate;
			this.crewmateChainOn = k.on;
		} else if (k.type === "service") {
			this.serviceProjectDir = k.project_dir;
			this.serviceName = k.service;
			this.serviceOn = k.on;
		} else if (k.type === "webhook") {
			this.webhookToken = k.token;
		}
	}

	private reset() {
		this.kind = "schedule";
		this.prompt = "";
		this.scheduleDays = [...WEEKDAYS];
		this.scheduleHour = 9;
		this.scheduleMinute = 0;
		this.customCronMode = false;
		this.customCron = "";
		this.intervalValue = 30;
		this.intervalUnit = "minutes";
		this.githubRepo = "";
		this.githubEvents = new Set();
		this.githubAssignee = "";
		this.githubFilters = [];
		this.githubFollowDays = null;
		this.githubExtra = {};
		this.filePath = "";
		this.fileGlob = "";
		this.crewmateChainFrom = "";
		this.crewmateIds = [];
		this.crewmateChainOn = "done";
		this.serviceProjectDir = "";
		this.serviceName = "";
		this.serviceOn = "failed";
		this.webhookToken = "";
		this.cooldownValue = null;
		this.cooldownUnit = "minutes";
		this.cooldownLoaded = null;
		this.maxPerHour = null;
		this.maxQueued = null;
		this.missed = "run_once";
		this.quietOk = false;
		this.readOnly = false;
		this.session = "";
		this.agentMayAsk = true;
		this.cardTimeout = null;
	}

	/**
	 * The limits as the wire carries them, always all of them: hostd keeps the stored limits of an automation that mentions
	 * none of them (a client from before them drops what it does not know), so a limit that is empty is sent as `null`.
	 * The missed-run policy is only for a schedule or an interval, and `run_once` is what absent means. A cooldown the
	 * fields cannot show exactly (90 s, 20 s) goes back as it was while it is not edited.
	 */
	toLimits(): Limits {
		return {
			cooldown_s: this.cooldownUntouched
				? this.cooldownLoaded!.secs
				: this.cooldownValue
					? intervalToSecs(this.cooldownValue, this.cooldownUnit)
					: null,
			max_per_hour: this.maxPerHour || null,
			max_queued: this.maxQueued || null,
			missed: this.hasMissedPolicy && this.missed !== "run_once" ? this.missed : null,
			quiet_ok: this.quietOk,
			read_only: this.readOnly,
			actions: this.agentMayAsk ? null : false,
			card_timeout_minutes:
				Number.isInteger(this.cardTimeout) && this.cardTimeout! >= 0 ? this.cardTimeout : null,
		};
	}

	/** The session rule as the wire carries it: `null` (follow the crewmate) is sent too, so an edit can take a stored rule away. */
	toSession(): SessionMode | null {
		return this.session || null;
	}

	/** The wire trigger kind for the chosen kind (a webhook without a token gets a fresh one). */
	toKind(): Trigger["kind"] {
		switch (this.kind) {
			case "schedule":
				return { type: "schedule", cron: this.scheduleCron };
			case "interval":
				return { type: "interval", every_secs: intervalToSecs(this.intervalValue ?? 0, this.intervalUnit) };
			case "github":
				return {
					...this.githubExtra,
					type: "github",
					repo: this.githubRepo.trim(),
					events: [...this.githubEvents],
					// Kept while there is one (an edit hands back what it loaded); required only by `issue_assigned`.
					...(this.assignee ? { assignee: this.assignee } : {}),
					// Empty sends none, so the server's default holds; kept (hidden) when the event is unticked, like the assignee.
					...(this.githubFollowDays !== null ? { follow_days: this.githubFollowDays } : {}),
					// None typed: none sent, so hostd stores no `filters` and an older client sees the shape it knows.
					...(this.githubFilters.length
						? {
								filters: this.githubFilters.map((r) => ({
									field: r.field,
									op: r.op,
									value: filterValues(r.value),
								})),
							}
						: {}),
				};
			case "file":
				return { type: "file", path: this.filePath.trim(), glob: this.fileGlob.trim() || undefined };
			case "crewmate":
				return { type: "crewmate", from_crewmate: this.crewmateChainFrom.trim(), on: this.crewmateChainOn };
			case "service":
				return {
					type: "service",
					project_dir: this.serviceProjectDir.trim(),
					service: this.serviceName.trim(),
					on: this.serviceOn,
				};
			case "webhook":
				return {
					type: "webhook",
					token: this.ensureWebhookToken(),
				};
		}
	}
}
