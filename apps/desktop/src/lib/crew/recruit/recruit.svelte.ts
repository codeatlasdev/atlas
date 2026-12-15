/**
 * Owns: the recruit conversation and its offer. Hiring a crewmate is a short chat that holds every answer here, on the
 * client, and creates nothing: the one `crewmate_create` is the Recruit button of the offer card. The same offer
 * finishes a crewmate an older client left half set up (`setup_step`): `RecruitFlow.finishing` fills it from the
 * record and saves with `crewmate_update`, clearing the step.
 *
 * Every question that can fail (a project the crew server cannot open) fails INLINE: the question stays on screen
 * and answerable. The pure parts (question order, role text, look kits, names) are in crewSetup.ts.
 */
import { invoke } from "@tauri-apps/api/core";
import { builtinAgent } from "#lib/agentRegistry.ts";
import { errText } from "#lib/api.ts";
import type { Crewmate, PermissionMode } from "#lib/crew.ts";
import {
	canAskFirst,
	charCount,
	dressedFor,
	getQuestion,
	nextStep,
	pickEngine,
	projectLabel,
	roleText,
	ROLE_MAX,
	nameTaken,
	validName,
	type RecruitQuestion,
	type RecruitStep,
	type RoleKey,
} from "#lib/crew/crewSetup.ts";
import { readyEngines } from "#lib/crew/readyEngines.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { reducedMotion } from "#lib/crew/motion.ts";
import { defaultLook, normalizeLook, randomLook, type CrewmateLook } from "#lib/crew/look.ts";
import { modeOf, selectableModes } from "#lib/crew/permissionMode.ts";
import { projectForServer, projectName, type CrewmateProjectRef } from "#lib/crew/projectRef.ts";
import { checkProjectOn } from "#lib/crew/recruit/projectCheck.ts";
import { listServerRepos } from "#lib/crew/remoteAgent.ts";
import { crewServerLabel, isCrewServerKey } from "#lib/crew/sshTarget.ts";
import { m } from "#lib/i18n/m.ts";
import { nameFrom, understand, type Understood } from "./understand.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** What a click that starts recruiting knows already. */
export interface RecruitSeed {
	hostKey?: string;
	/** One of the person's own projects (the IDE row menu): resolved to what the crew server can open. */
	project?: { name: string; path: string; branch?: string };
	/** The engine to start with (the onboarding's ready step), when it is ready on the server. */
	agent?: string;
}

/** A project of the person's own that the project question offers. */
export interface IdeProject {
	name: string;
	path: string;
	branch?: string;
}

export interface RecruitDraft {
	roleKey: RoleKey | null;
	/** The text the agent reads: English for a role button, the person's own words otherwise. */
	role: string;
	project: CrewmateProjectRef | null;
	name: string;
	agent: string;
	mode: PermissionMode;
	look: CrewmateLook;
}

export interface RecruitMessage {
	kind: "crewmate" | "user";
	text: string;
}

type Check = { ok: true; project: CrewmateProjectRef } | { ok: false; error: string };

export interface RecruitTiming {
	/** How long the crewmate "types" before each question. */
	typingMs: number;
	/** How long the face says hello after the crewmate is created, before its chat opens. */
	helloMs: number;
}

const calm = (ms: number) => (reducedMotion ? 0 : ms);

/** The crew server a click without one recruits on: the first reachable one (hosts[0] is this Mac, which has no crew). */
export function pickCrewServer() {
	return (
		crew.servers.find((h) => isCrewServerKey(h.key) && h.ok) ??
		crew.servers.find((h) => isCrewServerKey(h.key))
	);
}

export class RecruitFlow {
	/** Seeds the face (its blinking and glances) and the look until the crewmate has an id of its own. */
	readonly faceSeed = crypto.randomUUID();
	/** The crew server the crewmate is recruited on: the click's, else the first reachable; the offer can change it. */
	hostKey = $state("");
	/** `new`: nothing exists yet. `finish`: a crewmate that never finished setup; the offer saves onto it. */
	readonly kind: "new" | "finish";

	draft = $state<RecruitDraft>({
		roleKey: null,
		role: "",
		project: null,
		name: "",
		agent: "",
		mode: "ask",
		look: defaultLook(""),
	});
	/** The engines ready on the server (empty when finishing: its engine is its own). */
	engines = $state<{ id: string; label: string }[]>([]);
	/** No engine is ready on the crew server: the onboarding sets one up instead. */
	noEngine = $state(false);
	/** Why the crew server could not be asked which engines are ready (offline, a dropped connection): said in the chat, with Retry. NOT the onboarding: the server may be fine. */
	unreachable = $state("");
	/** The GitHub repositories the crew server can see, offered by the project question. */
	repos = $state<string[]>([]);
	/** The typed git URL failed on a GitHub repository while the server is not signed in: the error offers Connect GitHub. */
	needsGithub = $state(false);
	/** The offer's server was changed and its engines are being read. */
	switching = $state(false);
	/** What changing the offer's server took away (a folder it does not have, a name it already uses); said under the card. */
	notice = $state("");

	step = $state<RecruitStep>("role");
	messages = $state<RecruitMessage[]>([]);
	/** The live question; null while the crewmate "types" it. */
	question = $state<RecruitQuestion | null>(null);
	typing = $state(false);
	/** Free-text answer being typed. */
	input = $state("");
	/** Why the last answer was not taken; shown inside the question, which stays answerable. */
	inputError = $state("");
	/** An answer is being checked, or the offer is being saved. One guard for both: a second send does nothing. */
	busy = $state(false);
	/** Why Recruit failed; shown on the offer, which stays. */
	error = $state("");
	/** The face says hello (the crewmate exists, its chat is about to open). */
	hello = $state(false);
	/** Bumped when the face puts a kit on. */
	react = $state<{ n: number; part: "kit" }>({ n: 0, part: "kit" });
	/** Bumped when a write-in option was picked: the text box takes the cursor. */
	focusInput = $state(0);

	private readonly seed: RecruitSeed;
	private readonly existing?: Crewmate;
	private ide: readonly IdeProject[];
	private timing: RecruitTiming;
	/** Why the project the click named could not be used; says it when the project question comes. */
	private projectHint = "";
	private projectDirty = false;
	private disposed = false;

	constructor(
		seed: RecruitSeed = {},
		ide: readonly IdeProject[] = [],
		timing: Partial<RecruitTiming> = {},
		existing?: Crewmate,
	) {
		this.seed = seed;
		this.ide = ide;
		this.existing = existing;
		this.kind = existing ? "finish" : "new";
		this.timing = { typingMs: calm(timing.typingMs ?? 500), helloMs: calm(timing.helloMs ?? 1100) };
		this.hostKey = seed.hostKey ?? pickCrewServer()?.key ?? "";
		if (!existing) {
			this.draft.look = randomLook();
			return;
		}
		// hostd lists a project without a name: the offer card shows the repo or folder it points at.
		const p = existing.project;
		const name = projectName(p) ?? "";
		this.draft = {
			roleKey: null,
			role: existing.role ?? "",
			project:
				p?.kind === "git" && p.url
					? { kind: "git", name, url: p.url, branch: p.branch }
					: p?.path
						? { kind: "path", name, path: p.path, branch: p.branch }
						: null,
			name: existing.name,
			agent: existing.agent,
			mode: modeOf(existing),
			look: normalizeLook(existing.look, existing.id),
		};
		this.step = "offer";
	}

	/** A crewmate an older client left at a setup step: the same offer, filled from its record. */
	static finishing(c: Crewmate, hostKey: string, timing?: Partial<RecruitTiming>): RecruitFlow {
		return new RecruitFlow({ hostKey }, [], timing, c);
	}

	/** The names the crewmates of this server already have (the one being finished is not "taken" by itself). */
	private get takenNames(): string[] {
		return (
			crew.servers
				.find((h) => h.key === this.hostKey)
				?.crewmates.filter((c) => c.id !== this.existing?.id)
				.map((c) => c.name) ?? []
		);
	}

	/** Whether the chosen engine can ask before a tool call; one that cannot runs unattended, in Bypass. */
	get canAsk(): boolean {
		return this.existing ? this.existing.approval_supported !== false : canAskFirst(this.draft.agent);
	}

	/** The modes the person can pick on this server. */
	get modes(): PermissionMode[] {
		return selectableModes(crew.policyOf(this.hostKey));
	}

	get engineLabel(): string {
		const id = this.draft.agent;
		return this.engines.find((e) => e.id === id)?.label ?? builtinAgent(id)?.label ?? id;
	}

	/** Stop waiting: a panel that closed or restarted must not go on to open a chat. */
	dispose() {
		this.disposed = true;
	}

	private wait(ms: number): Promise<void> {
		const { promise, resolve } = Promise.withResolvers<void>();
		if (ms > 0) setTimeout(resolve, ms);
		else resolve();
		return promise;
	}

	// ─── the conversation ─────────────────────────────────────────────────────

	/** The name of the server on screen. */
	get serverName(): string {
		return crewServerLabel(crew.servers.find((h) => h.key === this.hostKey)?.name ?? this.hostKey);
	}

	/**
	 * Read what the server offers, then greet and ask the first question. Nothing is created. A server that cannot be
	 * reached is not "no engine": it stays `unreachable` (the panel says so and offers Retry); only a server that
	 * answered with nothing ready sends the person to the onboarding.
	 */
	async init(force = false): Promise<void> {
		if (this.existing) return;
		this.unreachable = "";
		this.noEngine = false;
		if (!this.hostKey) {
			// No crew server at all: the onboarding adds one.
			this.noEngine = true;
			return;
		}
		const known = crew.servers.find((h) => h.key === this.hostKey);
		// Only a server whose read failed is offline. One still connecting (its tunnel coming up) is read: the engine check
		// goes over SSH, not the tunnel.
		if (!force && known && crew.connOf(known) === "unreachable") {
			this.unreachable = m.crew_recruit_unreachable_offline();
			return;
		}
		// Reading the server takes seconds over SSH: the crewmate is typing from the first frame, never an empty panel.
		this.typing = true;
		await crew.loadPolicy(this.hostKey).catch(() => {});
		let ready: string[];
		try {
			ready = await readyEngines(this.hostKey);
		} catch (e) {
			if (this.disposed) return;
			this.typing = false;
			this.unreachable = errText(e);
			return;
		}
		if (this.disposed) return;
		if (!ready.length) {
			this.typing = false;
			this.noEngine = true;
			return;
		}
		this.useEngines(ready);
		void this.loadRepos();
		if (this.seed.project) {
			const r = await this.fromLocal(this.seed.project);
			if (r.ok) this.draft.project = r.project;
			else this.projectHint = r.error;
		}
		if (this.disposed) return;
		this.messages.push({ kind: "crewmate", text: m.crew_recruit_greeting() });
		await this.ask("role");
	}

	/** A Retry is reading the server: the button shows it. */
	retrying = $state(false);

	/** Try the server again after it could not be reached. */
	async retry(): Promise<void> {
		if (this.retrying) return;
		this.retrying = true;
		try {
			await this.init(true);
		} finally {
			this.retrying = false;
		}
	}

	/** The server's ready engines become the choices; the engine and mode start from what the server usually runs. */
	private useEngines(ready: string[]) {
		this.engines = ready.map((id) => ({ id, label: builtinAgent(id)?.label ?? id }));
		const usual = crew.servers.find((h) => h.key === this.hostKey)?.crewmates.find((c) => c.agent)?.agent;
		this.draft.agent = pickEngine(ready, this.seed.agent, usual);
		this.draft.mode = this.canAsk ? crew.policyOf(this.hostKey).default_approval : "bypass";
	}

	/** The repositories of the server's GitHub login, for the project question; none (not signed in, no `gh`) is no list. */
	private async loadRepos(): Promise<void> {
		const key = this.hostKey;
		const repos = await listServerRepos(key).catch(() => []);
		if (this.disposed || key !== this.hostKey) return;
		this.repos = repos;
		if (this.question?.step === "project") this.question = this.buildQuestion("project");
	}

	/** How many times "Other names" was pressed. */
	private nameRound = 0;

	/** "Other names": the name question shows the next suggested names, the same question otherwise. */
	moreNames(): void {
		if (this.question?.step !== "name" || this.busy) return;
		this.nameRound++;
		this.question = this.buildQuestion("name");
	}

	private buildQuestion(step: RecruitStep): RecruitQuestion {
		return getQuestion(step, {
			role: this.draft.roleKey,
			taken: this.takenNames,
			nameRound: this.nameRound,
			ideProjects: this.ide.map((p) => p.name),
			repos: this.repos,
			engines: this.engines,
			modes: this.modes,
		});
	}

	private async ask(step: RecruitStep): Promise<void> {
		this.step = step;
		this.question = null;
		this.typing = true;
		await this.wait(this.timing.typingMs);
		if (this.disposed) return;
		this.typing = false;
		this.question = this.buildQuestion(step);
		if (step === "project") {
			this.inputError = this.projectHint;
			this.projectHint = "";
		}
	}

	/**
	 * The person answered the live question: picked `option`, or typed `text`. An answer that is not taken (a project
	 * the server cannot open, a name too long) leaves the question where it is, with `inputError` saying why.
	 */
	async answer(a: { option?: string; text?: string }): Promise<void> {
		const q = this.question;
		if (!q || this.busy) return;
		this.busy = true;
		this.inputError = "";
		this.needsGithub = false;
		try {
			const shown = await this.take(q, a);
			if (shown === null) return;
			this.messages.push({ kind: "crewmate", text: q.text }, { kind: "user", text: shown });
			// A sentence that said more than the question asked: the crewmate says what it understood.
			if (this.ack) this.messages.push({ kind: "crewmate", text: this.ack });
			this.ack = "";
			this.input = "";
			const next = nextStep(q.step, {
				project: this.draft.project !== null,
				engines: this.engines.length,
				canAsk: this.canAsk,
				name: this.draft.name !== "",
			});
			await this.ask(next);
		} finally {
			this.busy = false;
		}
	}

	/** Apply an answer to the draft; what the person's bubble says, or null when it was not taken. */
	private async take(q: RecruitQuestion, a: { option?: string; text?: string }): Promise<string | null> {
		const option = a.option ? q.options?.find((o) => o.id === a.option) : undefined;
		if (a.option && (!option || option.write)) {
			this.focusInput++;
			return null;
		}
		const text = (a.text ?? "").trim();
		const d = this.draft;
		switch (q.step) {
			case "role": {
				if (option) {
					d.roleKey = option.id as RoleKey;
					d.role = roleText(option.id as Exclude<RoleKey, "other">);
				} else {
					if (!text) return null;
					// "você é o Carlos e vai revisar os PRs": the job is the part that says what it does, and the name is kept.
					const u = understand(text);
					const role = (u.name && u.role) || text;
					if (charCount(role) > ROLE_MAX) return this.refuse(m.crew_recruit_error_role_long());
					d.roleKey = "other";
					d.role = role;
					await this.takeExtras(u, "role");
				}
				this.dress();
				return option?.title ?? text;
			}
			case "project": {
				if (option?.id === "none") {
					d.project = null;
					return option.title;
				}
				if (!option && !text) return null;
				const ide = option ? this.ide.find((p) => `ide:${p.name}` === option.id) : undefined;
				const repo = option?.id.startsWith("repo:") ? option.id.slice(5) : undefined;
				const r: Check = ide
					? await this.fromLocal(ide)
					: repo
						? {
								ok: true,
								project: {
									kind: "git",
									name: repo.split("/").pop() ?? repo,
									url: `https://github.com/${repo}`,
								},
							}
						: await this.checkProject(text);
				if (!r.ok) return this.refuse(r.error);
				d.project = r.project;
				return projectLabel(r.project);
			}
			case "name": {
				if (!text) return null;
				// Read as a person wrote it: "Você é o Carlos" is Carlos, "nome: Nina" is Nina; a sentence with no name in it
				// is asked again, never taken whole as the name.
				const u = nameFrom(text);
				if (!u?.name)
					return this.refuse(
						m.crew_recruit_error_name_none({ example: this.question?.chips?.[0] ?? "Nami" }),
					);
				const name = validName(u.name);
				if (!name) return this.refuse(m.crew_recruit_error_name());
				if (nameTaken(name, this.takenNames)) return this.refuse(m.crew_recruit_error_name_taken({ name }));
				d.name = name;
				await this.takeExtras(u, "name");
				return text;
			}
			case "engine":
				if (!option) return null;
				d.agent = option.id;
				if (!this.canAsk) d.mode = "bypass";
				return option.title;
			case "mode":
				if (!option) return null;
				d.mode = option.id as PermissionMode;
				return option.title;
			case "offer":
				return null;
		}
	}

	/** What the crewmate says after an answer that gave more than was asked ("" when nothing). */
	private ack = "";

	/**
	 * What a sentence gave besides the answer to the question (`asked`): the name, the job, a project. Each is taken when
	 * it is valid and not already settled, and the crewmate acknowledges what it understood.
	 */
	private async takeExtras(u: Understood, asked: "role" | "name"): Promise<void> {
		const d = this.draft;
		if (asked === "role" && u.name && !d.name) {
			const name = validName(u.name);
			if (name && !nameTaken(name, this.takenNames)) d.name = name;
		}
		if (asked === "name" && u.role) {
			d.roleKey = "other";
			d.role = u.role.slice(0, ROLE_MAX);
			this.dress();
		}
		if (u.project && !d.project) {
			const r = await this.checkProject(u.project);
			if (r.ok) d.project = r.project;
		}
		// The name question is always acknowledged (the crewmate takes its name); a job answer only when it named it too.
		if (d.name && (asked === "name" || u.name))
			this.ack = u.role
				? m.crew_recruit_ack_name_role({ name: d.name, role: d.role })
				: m.crew_recruit_ack_name({ name: d.name });
	}

	private refuse(error: string): null {
		this.inputError = error;
		return null;
	}

	/** Put on the kit of the chosen job: the face equips it with the editor's animation. */
	private dress() {
		const look = dressedFor(this.draft.look, this.draft.roleKey);
		if (look === this.draft.look) return;
		this.draft.look = look;
		this.react = { n: this.react.n + 1, part: "kit" };
	}

	// ─── projects, checked on the crew server ─────────────────────────────────

	/** One of the person's own projects, as the crew server can get it (its git origin; this Mac's path means nothing there). */
	async fromLocal(p: IdeProject): Promise<Check> {
		const origin = await invoke<{ url: string | null }>("project_git_info", { path: p.path })
			.then((i) => i.url)
			.catch(() => null);
		const r = projectForServer(p, origin, this.hostKey);
		return r.ok ? { ok: true, project: r.project } : { ok: false, error: r.error };
	}

	/** A typed project, checked on this crew server (`projectCheck.ts`); an unreadable GitHub repository offers Connect GitHub. */
	async checkProject(raw: string): Promise<Check> {
		const r = await checkProjectOn(this.hostKey, raw);
		this.needsGithub = !r.ok && r.connectGithub === true;
		return r;
	}

	// ─── the offer ────────────────────────────────────────────────────────────

	/** Why `raw` cannot be the name ("" when it can): hostd's own rule, then a name already on this server's crew. */
	nameProblem(raw: string): string {
		const name = validName(raw);
		if (!name) return m.crew_recruit_error_name();
		return nameTaken(name, this.takenNames) ? m.crew_recruit_error_name_taken({ name }) : "";
	}

	/** Edit a field of the offer; false (nothing changed) when the name would be refused. */
	setName(raw: string): boolean {
		if (this.nameProblem(raw)) return false;
		this.draft.name = validName(raw)!;
		return true;
	}

	setRole(raw: string): boolean {
		const role = raw.trim();
		if (charCount(role) > ROLE_MAX || (!role && this.kind === "new")) return false;
		this.draft.role = role;
		return true;
	}

	/** Change the project; the error to show, "" when taken. An empty one clears it (a crewmate cannot lose its project). */
	async setProject(raw: string): Promise<string> {
		if (!raw.trim()) {
			if (this.kind === "new") this.draft.project = null;
			return "";
		}
		this.busy = true;
		try {
			const r = await this.checkProject(raw);
			if (!r.ok) return r.error;
			this.draft.project = r.project;
			this.projectDirty = true;
			return "";
		} finally {
			this.busy = false;
		}
	}

	/**
	 * Recruit on another crew server (the offer's Server row). Its engines are read first and the offer only moves when it
	 * can recruit there; what the new server does not have (a folder, a free name) is cleared and said in `notice`.
	 */
	async setServer(key: string): Promise<void> {
		if (key === this.hostKey || this.busy || this.switching || this.existing) return;
		this.switching = true;
		this.error = "";
		this.notice = "";
		const name = crewServerLabel(crew.servers.find((h) => h.key === key)?.name ?? key);
		try {
			await crew.loadPolicy(key).catch(() => {});
			const ready = await readyEngines(key);
			if (!ready.length) {
				this.error = m.crew_recruit_server_unusable({
					server: name,
					reason: m.crew_recruit_server_no_engine(),
				});
				return;
			}
			this.hostKey = key;
			this.repos = [];
			this.useEngines(ready);
			void this.loadRepos();
			const notices: string[] = [];
			const p = this.draft.project;
			if (p?.kind === "path" && p.path && !(await this.checkProject(p.path)).ok) {
				this.draft.project = null;
				notices.push(m.crew_recruit_server_project_dropped({ path: p.path, server: name }));
			}
			if (this.draft.name && nameTaken(this.draft.name, this.takenNames)) {
				notices.push(m.crew_recruit_error_name_taken({ name: this.draft.name }));
				this.draft.name = "";
			}
			this.notice = notices.join(" ");
		} catch (e) {
			this.error = m.crew_recruit_server_unusable({ server: name, reason: errText(e) });
		} finally {
			this.switching = false;
		}
	}

	setEngine(id: string) {
		this.draft.agent = id;
		if (!this.canAsk) this.draft.mode = "bypass";
	}

	setLook(look: CrewmateLook) {
		this.draft.look = look;
		this.react = { n: this.react.n + 1, part: "kit" };
	}

	/**
	 * Recruit: the one `crewmate_create`, with every field (a failure keeps the offer and says why), then the face says
	 * hello and the new crewmate's chat opens. Finishing saves onto the record instead and clears its setup step.
	 */
	async accept(): Promise<void> {
		if (this.busy) return;
		this.busy = true;
		this.error = "";
		const d = this.draft;
		try {
			if (this.existing) {
				await crew.updateCrewmate(this.hostKey, this.existing.id, {
					name: d.name,
					role: d.role,
					look: d.look,
					...(this.canAsk ? { approval: d.mode } : {}),
					...(this.projectDirty ? { project: d.project } : {}),
					setup_step: null,
				});
				return;
			}
			const id = await crew.createCrewmate(this.hostKey, {
				name: d.name,
				role: d.role,
				agent: d.agent,
				// Headless (hostd runs the engine's turns itself): the reply and every step stream into the chat as they
				// happen, approvals outlast a closed app and usage is counted (docs/crew.md, "Durable approvals").
				engine: { kind: d.agent },
				look: d.look,
				...(this.canAsk ? { approval: d.mode } : {}),
				...(d.project ? { project: d.project } : {}),
			});
			this.hello = true;
			await this.wait(this.timing.helloMs);
			if (!this.disposed) await crewNav.openChat(this.hostKey, id);
		} catch (e) {
			this.hello = false;
			this.error = m.crew_recruit_error_create({ reason: errText(e) });
		} finally {
			this.busy = false;
		}
	}
}
