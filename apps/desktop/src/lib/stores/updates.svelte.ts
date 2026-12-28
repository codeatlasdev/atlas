import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { toast } from "@codeatlasdev/ui";
import { marked } from "#lib/shell/notice.svelte.ts";
import { api, errText } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";
import {
	resolveSection,
	type SettingsSection,
	type SettingsTab,
	type SettingsTarget,
} from "#lib/settings/targets.ts";
import { sound } from "#lib/sound/sound.svelte.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import {
	CHECK_EVERY_MS,
	EMPTY_PREFS,
	EMPTY_PROGRESS,
	blurbOf,
	finishOutcome,
	finishToast,
	justUpdated,
	parseChannelState,
	parseChannelViews,
	parseNotes,
	parsePrefs,
	phaseFromLog,
	reduceProgress,
	selectNotes,
	shouldNotify,
	shouldRecheck,
	showPill,
	stepsFrom,
	type Channel,
	type ChannelAction,
	type ChannelState,
	type ChannelView,
	type InstallOutcome,
	type ProgressEvent,
	type ReleaseNotes,
	type Scope,
	type UpdatePrefs,
} from "#lib/updates.ts";

interface SystemInfo {
	app: { version: string; bundle: string | null; linked_to: string | null; dev: boolean };
	cli: {
		path: string | null;
		version: string | null;
		linked_to: string | null;
		error: string | null;
		needs_path: boolean;
	};
}

export interface Release {
	version: string;
	url: string;
	published_at: string;
	notes: string;
	/** The channel `version` was cut for. */
	channel: Channel;
	/** What installing `version` is for this app (`update` only when it is strictly newer). */
	action: ChannelAction;
	downgrade: boolean;
	/** Computed in Rust (SemVer precedence): installed CLI / this app is older than `version`. */
	cli_behind: boolean;
	app_behind: boolean;
	/** Installed CLI / this app is newer than `version` (only an explicit downgrade installs it). */
	cli_ahead: boolean;
	app_ahead: boolean;
	/** This app's version was withdrawn (`data/yanked.json`): why, and what replaces it; null when it was not. */
	yanked: { version: string; reason: string; replacement: string | null } | null;
}

export type { SettingsSection, SettingsTab } from "#lib/settings/targets.ts";

type Run = "update" | "reinstall" | "unlink";

class Updates {
	info = $state<SystemInfo | null>(null);
	release = $state<Release | null>(null);
	error = $state<string | null>(null);
	checking = $state(false);
	running = $state<null | Run>(null);
	/** How the last install ended; drives the step list. */
	outcome = $state<InstallOutcome>("running");
	log = $state<string[]>([]);
	/** Why the last install failed (the CLI's last line); null until it does. */
	failure = $state<string | null>(null);
	/** Structured install progress (phases, download bytes, terminal-host outcome). */
	progress = $state({ ...EMPTY_PROGRESS });
	/** Bytes the pending update downloads (null while unknown). */
	size = $state<number | null>(null);
	relaunchNeeded = $state(false);
	open = $state(false);
	section = $state<SettingsSection>("general");
	/** Tab of the open section; meaningless (and ignored) when the section has no tabs. */
	tab = $state<SettingsTab>("editor");
	/** Row id Settings scrolls to and flashes once its page renders; cleared by the dialog when done. */
	reveal = $state<string | null>(null);
	/**
	 * A request to open a crew server's settings page, which is part of the Crew workspace and not of the Settings dialog:
	 * a deep link (`show("crew-telegram")`) or a search hit lands here and the workspace takes it (it also switches to
	 * Crew). `hostKey` is absent when the link names no server: the page picks the open crewmate's.
	 */
	crewServer = $state<{ hostKey?: string; section?: string; item?: string } | null>(null);
	/** Search box text; lives here so it survives reopening and so `show` can clear it. */
	query = $state("");
	checkedAt = $state<number | null>(null);
	prefs = $state<UpdatePrefs>({ ...EMPTY_PREFS });

	/** Update channel (shared with the CLI through `~/.atlas/update-channel`, never in settings.json). */
	channelState = $state<ChannelState | null>(null);
	/** The three cards with what each offers now; empty until the first (successful) fetch. */
	channels = $state<ChannelView[]>([]);
	channelsLoading = $state(false);
	/** Set when the last `update_channels` failed (offline): the cards render from copy alone. */
	channelsError = $state<string | null>(null);

	/** "What's new" sheet. */
	whatsNewOpen = $state(false);
	notes = $state<ReleaseNotes[]>([]);
	notesLoading = $state(false);
	/** Why the notes could not load: the backend's reason, "" when it gave none (the sheet words that), null while fine. */
	notesError = $state<string | null>(null);
	/** The version the sheet asked notes for: the empty state names it. */
	notesFor = $state<string | null>(null);
	/** The sheet shows only the entries about this area (the Crew footer item); null shows every entry. */
	whatsNewScope = $state<Scope | null>(null);
	/** For a scoped sheet: the version after which news counts, the last one the person saw. */
	whatsNewSince = $state<string | null>(null);
	/** "Updated to X" card shown once after an update. */
	updatedTo = $state<string | null>(null);

	/** Go to a section (and tab, and row) of Settings. A section without a tab target keeps the current tab. */
	select = (t: SettingsTarget) => {
		this.section = t.section;
		if (t.tab) this.tab = t.tab;
		this.reveal = t.item ?? null;
		this.query = "";
	};

	/**
	 * Open Settings on whatever `target` names: a section, `section/tab`, a row id (the row is revealed) or an id
	 * an older version used. See `resolveSection`.
	 */
	show = (target?: string) => {
		const t = target === undefined ? { section: this.section } : resolveSection(target);
		if (t.section === "crew-server") {
			this.openCrewServer({ section: t.tab, item: t.item });
			return;
		}
		this.select(t);
		this.open = true;
		if (this.section === "general") this.check();
	};

	/** Leave Settings for a crew server's page (see `crewServer`). */
	openCrewServer = (r: { hostKey?: string; section?: string; item?: string }) => {
		this.crewServer = r;
		this.open = false;
	};

	/** Dev builds and `atlas link` must not be overwritten by a release. */
	linked = $derived(!!(this.info?.cli.linked_to || this.info?.app.linked_to));
	/** A debug/dev app (cargo tauri dev) or a linked checkout. */
	dev = $derived(this.linked || !!this.info?.app.dev);
	cliBehind = $derived(this.release?.cli_behind ?? false);
	appBehind = $derived(this.release?.app_behind ?? false);
	/** Only a strictly newer release is an update: a lower channel's offer is never one. */
	available = $derived(this.cliBehind || this.appBehind);
	/** The followed channel's newest offer is older than what runs: explained, never installed unasked. */
	aheadOfChannel = $derived(this.release?.downgrade ?? false);
	/** The pill in the sidebar: available, not skipped, not a dev build. */
	pill = $derived(showPill(this.available, this.dev, this.prefs, this.release?.version));
	steps = $derived(stepsFrom(this.progress, this.outcome, this.relaunchNeeded));

	/** The last install asked for, to run it again after a failure. */
	#last: [Run, string, Record<string, unknown>?] | null = null;
	#started = false;
	#unlisten: UnlistenFn[] = [];
	#timer: number | null = null;
	/** The running install speaks the `@@atlas` protocol: do not also guess phases from its text. */
	#structured = false;

	async init() {
		if (this.#started) return;
		this.#started = true;
		this.prefs = parsePrefs((await api.settings()).updates);
		await this.loadChannelState();
		this.#unlisten.push(
			await listen<string>("updates://log", (e) => {
				this.log.push(e.payload);
				if (this.log.length > 500) this.log.splice(0, this.log.length - 500);
				// An older CLI has no `@@atlas` protocol: its plain lines still advance the phases.
				const p = phaseFromLog(e.payload);
				if (p && !this.#structured) this.progress = reduceProgress(this.progress, p);
			}),
			await listen<ProgressEvent>("updates://progress", (e) => {
				this.#structured = true;
				this.progress = reduceProgress(this.progress, e.payload);
			}),
			await getCurrentWindow().onFocusChanged(({ payload }) => {
				if (payload && shouldRecheck(this.prefs, this.checkedAt, Date.now())) void this.check();
			}),
		);
		// the hourly update check
		// ast-grep-ignore: raw-set-interval
		this.#timer = window.setInterval(() => {
			if (this.prefs.auto) void this.check();
		}, CHECK_EVERY_MS);
		await this.check();
		await this.#afterUpdate();
		await this.#offerPath();
	}

	/** A downloaded app installs the CLI but edits no shell file: ask, once. Settings keeps the button. */
	async #offerPath() {
		if (!this.info?.cli.needs_path || this.prefs.pathOffered) return;
		toast.info(m.settings_updates_path_missing(), {
			duration: Number.POSITIVE_INFINITY,
			action: { label: m.settings_updates_add_to_path(), onClick: () => void this.addToPath() },
		});
		await this.#save({ pathOffered: true });
	}

	addToPath = async () => {
		try {
			await invoke("cli_add_to_path");
			marked("added").success(m.settings_updates_path_added());
			this.info = await invoke<SystemInfo>("system_info");
		} catch (e) {
			toast.error(errText(e));
		}
	};

	dispose() {
		this.#unlisten.forEach((u) => u());
		this.#unlisten = [];
		clearInterval(this.#timer ?? undefined);
		this.#timer = null;
		this.#started = false;
	}

	async #save(patch: Partial<UpdatePrefs>) {
		this.prefs = { ...this.prefs, ...patch };
		await api.settingsPatch({ updates: $state.snapshot(this.prefs) });
	}

	/** First launch of a newer version: remember it and offer the notes once. */
	async #afterUpdate() {
		const running = this.info?.app.version;
		if (!running) return;
		if (justUpdated(this.prefs, running)) this.updatedTo = running;
		if (this.prefs.lastSeen !== running) await this.#save({ lastSeen: running });
	}

	async check() {
		if (this.checking) return;
		this.checking = true;
		this.error = null;
		try {
			this.info = await invoke<SystemInfo>("system_info");
			await this.loadChannelState();
			this.release = await invoke<Release>("latest_release");
			this.checkedAt = Date.now();
			void this.#loadSize();
			await this.#notify();
		} catch (e) {
			this.error = errText(e);
		} finally {
			this.checking = false;
		}
	}

	async loadChannelState() {
		try {
			this.channelState = parseChannelState(await invoke("update_channel_get"));
		} catch (e) {
			this.error = errText(e);
		}
	}

	/** The cards with live offers. Until they arrive, and after a failure (`channelsError`), the copy-only cards show. */
	async loadChannels() {
		if (this.channelsLoading) return;
		this.channelsLoading = true;
		this.channelsError = null;
		try {
			await this.loadChannelState();
			// The channels are known without the network: only what they offer waits for it.
			if (!this.channels.length)
				this.channels = parseChannelViews(await invoke("update_channels_offline").catch(() => []));
			this.channels = parseChannelViews(await invoke("update_channels"));
		} catch (e) {
			this.channelsError = errText(e);
		} finally {
			this.channelsLoading = false;
		}
	}

	/** Follow `channel` (persisted for the CLI too), then look again. Never installs anything. */
	setChannel = async (channel: Channel): Promise<boolean> => {
		try {
			this.channelState = parseChannelState(await invoke("update_channel_set", { channel }));
		} catch (e) {
			toast.error(errText(e));
			return false;
		}
		this.notes = [];
		await Promise.all([this.check(), this.loadChannels()]);
		return true;
	};

	/** Download size of the pending update, for the sheet's button. Best effort. */
	async #loadSize() {
		const r = this.release;
		this.size = null;
		if (!r || !this.available) return;
		this.size = await invoke<number | null>("update_size", {
			version: r.version,
			cli: r.cli_behind,
			app: r.app_behind,
		}).catch(() => null);
	}

	/** Native notification once per version, through the same path (and switch) as agent alerts. */
	async #notify() {
		const v = this.release?.version;
		if (!v || !this.pill) return;
		if (!shouldNotify(this.prefs, v, { notificationsOn: agents.notify.enabled, linked: this.dev })) return;
		await this.#save({ notified: v });
		sound.play("update");
		void invoke("agent_notify", {
			title: m.tray_recommend_update_title({ version: v }),
			body: m.settings_updates_notify_body(),
			sound: false,
		}).catch(() => {});
	}

	/**
	 * Notes the sheet shows: installed→latest while an update is on offer, the version that
	 * just got installed after an update, otherwise the release this app runs. The sheet always ends in one of
	 * three states: notes, "couldn't load" (with the reason, and Retry) or "no entry for this version"; opening it
	 * before the first check has read the running version reads it here instead of showing an empty sheet.
	 */
	async loadNotes() {
		this.notesLoading = true;
		this.notesError = null;
		try {
			this.info ??= await invoke<SystemInfo>("system_info");
			const running = this.info.app.version;
			if (this.whatsNewScope) {
				// The versions after the last one seen, up to this app's: none when the last seen is this app's own (nothing to read).
				const from = this.whatsNewSince ?? running;
				this.notesFor = from;
				this.notes = from === running ? [] : await this.notesBetween(from, running);
				return;
			}
			const to = this.updatedTo ?? (this.available ? this.release?.version : running) ?? running;
			const from = this.updatedTo || !this.available ? to : running;
			this.notesFor = to;
			const all = await invoke<ReleaseNotes[]>("releases_between", { from, to });
			this.notes = selectNotes(all, from, to);
		} catch (e) {
			this.notes = [];
			// "" when the backend gave no reason: the sheet words that itself (`settings_updates_github_unreachable`).
			this.notesError = errText(e).trim();
		} finally {
			this.notesLoading = false;
		}
	}

	/** The published releases in `(from, to]` (just `to` when they are the same), newest first. Throws when GitHub cannot be read. */
	notesBetween = async (from: string, to: string): Promise<ReleaseNotes[]> =>
		selectNotes(await invoke<ReleaseNotes[]>("releases_between", { from, to }), from, to);

	/** One line about release `version` for the "Updated to" card; "" when unavailable (offline). */
	summaryOf = async (version: string): Promise<string> => {
		const cached = this.notes.find((n) => n.version === version);
		if (cached) return blurbOf(parseNotes(cached.notes));
		try {
			const all = await invoke<ReleaseNotes[]>("releases_between", { from: version, to: version });
			const n = selectNotes(all, version, version)[0];
			return n ? blurbOf(parseNotes(n.notes)) : "";
		} catch {
			return "";
		}
	};

	/** Open the sheet on the available update, the version just installed, or the running one. */
	showWhatsNew = () => {
		this.whatsNewScope = null;
		this.whatsNewSince = null;
		this.whatsNewOpen = true;
		void this.loadNotes();
	};

	/** Open the sheet on the entries about `scope` in the releases after `since` (the Crew footer item). */
	showScopedNews = (scope: Scope, since: string | null) => {
		this.whatsNewScope = scope;
		this.whatsNewSince = since;
		this.whatsNewOpen = true;
		void this.loadNotes();
	};

	/** Clears the "Updated to X" state (card dismissed or sheet closed). */
	dismissUpdated = () => (this.updatedTo = null);

	skipVersion = async () => {
		const v = this.release?.version;
		if (!v) return;
		await this.#save({ skipped: v });
		this.whatsNewOpen = false;
		toast.info(m.settings_updates_toast_skipped({ version: v }));
	};

	/** Take back "Skip this version": the pill and the notification return. */
	unskip = () => this.#save({ skipped: null, notified: null });

	setAuto = (auto: boolean) => this.#save({ auto });

	/** Explicit check (palette, Settings): always says what it found. */
	checkNow = async () => {
		await this.check();
		if (this.error) toast.error(this.error);
		else if (this.dev) toast.info(m.tray_page_dev_build_hint());
		else if (!this.available) toast.success(m.settings_updates_headline_current());
		else if (this.pill) this.showWhatsNew();
		else toast.info(m.settings_updates_toast_available_skipped({ version: this.release?.version ?? "" }));
	};

	/** Run the failed install again, with the same arguments. */
	retry = () => (this.#last ? this.run(...this.#last) : undefined);

	/** Forget a failed install once the person has seen it: the next look starts clean. */
	dismissFailure = () => {
		if (this.outcome !== "failed") return;
		this.outcome = "running";
		this.failure = null;
		this.log = [];
		this.progress = { ...EMPTY_PROGRESS };
	};

	private async run(kind: Run, cmd: string, args?: Record<string, unknown>) {
		this.#last = [kind, cmd, args];
		this.running = kind;
		this.outcome = "running";
		this.failure = null;
		this.log = [];
		this.progress = { ...EMPTY_PROGRESS };
		this.#structured = false;
		try {
			const res = await invoke<boolean | null>(cmd, args);
			// Progress events and the command result travel on separate channels: let the last
			// `@@atlas` lines land before deciding how the run ended.
			const { promise: landed, resolve } = Promise.withResolvers<void>();
			setTimeout(resolve, 0);
			await landed;
			const ended = finishOutcome(this.progress);
			this.outcome = ended;
			if (ended === "done" && res === true) this.relaunchNeeded = true;
			// The sheet has no copy for a managed install, so its toast is shown either way.
			if (ended === "managed" || !this.whatsNewOpen) {
				const t = finishToast(kind, ended, this.progress.managed);
				toast[t.level](t.text);
			}
			await this.check();
			// The app bundle itself may have been replaced even when we could not detect it.
			if (kind === "reinstall") this.relaunchNeeded = true;
		} catch (e) {
			this.outcome = "failed";
			this.failure = errText(e);
			// The sheet shows the failure inline with Retry; elsewhere a toast is all there is.
			if (!this.whatsNewOpen) toast.error(this.failure, 10_000);
		} finally {
			this.running = null;
		}
	}

	updateAll = () => this.run("update", "update_all");
	/** "Install now" on a managed package: the click is the confirmation, `pkexec` asks for the password. */
	installPackage = () => this.run("update", "update_all", { confirmed: true });
	/** Explicit "Install X now (downgrade)": the CLI is told `--downgrade --yes`; the channel stays as persisted. */
	downgrade = () => this.run("update", "update_all", { downgrade: true });
	reinstall = () => this.run("reinstall", "reinstall_app");
	unlink = () => this.run("unlink", "unlink");
	relaunch = () => invoke("relaunch").catch((e) => toast.error(errText(e)));
}

export const updates = new Updates();
