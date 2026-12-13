/**
 * Form state of the add / edit automation dialog: the fields of every trigger kind, loading them from an existing
 * trigger, and building the wire `Trigger` back. The dialog and its field components only bind to this.
 */
import type { MissedPolicy, Trigger, TriggerKind } from "#lib/crew.ts";
import {
	cronFromSchedule,
	describeTrigger,
	intervalFromSecs,
	intervalToSecs,
	scheduleFromCron,
	type IntervalUnit,
} from "#lib/crew/automations.ts";

const WEEKDAYS = [1, 2, 3, 4, 5];

/** The optional limits of an automation (#690): the fields of the wire `Trigger` that are not its kind. */
export type Limits = {
	cooldown_s: number | null;
	max_per_hour: number | null;
	max_queued: number | null;
	missed: MissedPolicy | null;
	quiet_ok: boolean;
};

export class AutomationForm {
	kind = $state<TriggerKind>("schedule");
	prompt = $state("");

	scheduleDays = $state<number[]>([...WEEKDAYS]);
	scheduleHour = $state(9);
	scheduleMinute = $state(0);
	customCronMode = $state(false);
	customCron = $state("");

	intervalValue = $state(30);
	intervalUnit = $state<IntervalUnit>("minutes");

	githubRepo = $state("");
	githubEvents = $state<Set<string>>(new Set());
	/** The loaded GitHub automation's other fields, handed back untouched by `toKind`. */
	githubExtra: Record<string, unknown> = {};

	filePath = $state("");
	fileGlob = $state("");

	crewmateChainFrom = $state("");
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

	/** True when the fields of the chosen kind (plus the prompt) are enough to save. */
	get valid(): boolean {
		if (!this.prompt.trim() || !this.limitsValid) return false;
		switch (this.kind) {
			case "schedule":
				return !!this.scheduleCron;
			case "interval":
				return this.intervalValue >= 1;
			case "github":
				return !!this.githubRepo.trim();
			case "file":
				return !!(this.filePath.trim() || this.fileGlob.trim());
			case "crewmate":
				return !!this.crewmateChainFrom.trim();
			case "service":
				return !!this.serviceName.trim();
			case "webhook":
				return true;
		}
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
			// Fields the form has no control for (authors, allow_auto, handle, assignee, ...): saving the edit
			// replaces the whole automation, so dropping them here would reset them on the server.
			const { type: _t, repo: _r, events: _e, ...extra } = k;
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
		this.githubExtra = {};
		this.filePath = "";
		this.fileGlob = "";
		this.crewmateChainFrom = "";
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
	}

	/**
	 * The limits as the wire carries them, always all five: hostd keeps the stored limits of an automation that mentions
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
		};
	}

	/** The wire trigger kind for the chosen kind (a webhook without a token gets a fresh one). */
	toKind(): Trigger["kind"] {
		switch (this.kind) {
			case "schedule":
				return { type: "schedule", cron: this.scheduleCron };
			case "interval":
				return { type: "interval", every_secs: intervalToSecs(this.intervalValue, this.intervalUnit) };
			case "github":
				return {
					...this.githubExtra,
					type: "github",
					repo: this.githubRepo.trim(),
					events: [...this.githubEvents],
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
					token: this.webhookToken || crypto.randomUUID().replace(/-/g, "").slice(0, 24),
				};
		}
	}
}
