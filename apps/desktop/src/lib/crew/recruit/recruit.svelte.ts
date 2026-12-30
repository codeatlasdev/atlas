/**
 * Owns: the recruit conversation and its offer. Hiring a crewmate is a short chat that holds every answer here, on the
 * client, and creates nothing: the one `crewmate_create` is the Recruit button of the offer card. The same offer
 * finishes a crewmate an older client left half set up (`setup_step`): `RecruitFlow.finishing` fills it from the
 * record and saves with `crewmate_update`, clearing the step.
 *
 * The crewmate is on stage from the first frame and speaks in its own voice. An answer is read at once (`understand.ts`,
 * the face nods and the draft fills), then the crew server's engine may answer for the crewmate (`crew_recruit_turn`,
 * `recruitTurn.ts`): its words replace the next canned question. No cap, an engine that cannot speak, a failure or a
 * wait over `turnMs` leave the canned reaction and question: the engine never blocks the conversation.
 *
 * Every question that can fail (a project the crew server cannot open) fails INLINE: the question stays on screen
 * and answerable. The pure parts (question order, role text, look kits, names) are in crewSetup.ts.
 */
import { invoke } from "@tauri-apps/api/core";
import { BUILTIN_AGENTS, builtinAgent } from "#lib/agentRegistry.ts";
import { errText } from "#lib/api.ts";
import { invokeHost } from "#lib/host.ts";
import type { Crewmate, PermissionMode } from "#lib/crew.ts";
import {
	canAskFirst,
	charCount,
	dressedFor,
	getQuestion,
	lookChoices,
	nextStep,
	pickEngine,
	projectLabel,
	reaction,
	roleText,
	ROLE_MAX,
	nameTaken,
	validName,
	type RecruitQuestion,
	type RecruitStep,
	type RoleKey,
} from "#lib/crew/crewSetup.ts";
import { readyEngines, stateHere } from "#lib/crew/readyEngines.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { reducedMotion } from "#lib/crew/motion.ts";
import type { EquipPart } from "#lib/crew/rig.ts";
import { defaultLook, normalizeLook, randomLook, type CrewmateLook } from "#lib/crew/look.ts";
import { modeOf, selectableModes } from "#lib/crew/permissionMode.ts";
import { projectForServer, projectName, type CrewmateProjectRef } from "#lib/crew/projectRef.ts";
import { checkProjectOn } from "#lib/crew/recruit/projectCheck.ts";
import { hostCall } from "#lib/host.ts";
import { listServerRepos } from "#lib/crew/remoteAgent.ts";
import { crewServerLabel, isCrewServerKey } from "#lib/crew/sshTarget.ts";
import { m } from "#lib/i18n/m.ts";
import { appLocale } from "#lib/i18n/locale.svelte.ts";
import { parseTurnReply, refusedEngine, TURN_WAIT_MS, type TurnReply } from "./recruitTurn.ts";
import type { IdeProject, OfferEdit, RecruitDraft, RecruitMessage, RecruitTiming } from "./recruitTypes.ts";
import { intentOf, nameFrom, understand, type Understood } from "./understand.ts";
import { crew } from "#lib/stores/crew.svelte.ts";

/** What a click that starts recruiting knows already. */
export interface RecruitSeed {
	hostKey?: string;
	/** One of the person's own projects (the IDE row menu): resolved to what the crew server can open. */
	project?: { name: string; path: string; branch?: string };
	/** The engine to start with (the onboarding's ready step), when it is ready on the server. */
	agent?: string;
}

type Check = { ok: true; project: CrewmateProjectRef } | { ok: false; error: string };

const calm = (ms: number) => (reducedMotion ? 0 : ms);

/** The crew server a click without one recruits on: the first reachable one; `undefined` with none (then it is this computer). */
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
	edit = $state<OfferEdit | null>(null);
	/** Why the last answer was not taken; shown inside the question, which stays answerable. */
	inputError = $state("");
	/** An answer is being checked, or the offer is being saved. One guard for both: a second send does nothing. */
	busy = $state(false);
	/** Why Recruit failed; shown on the offer, which stays. */
	error = $state("");
	/** The face says hello (the crewmate exists, its chat is about to open). */
	hello = $state(false);
	/** The crew server is being read: the face sleeps until the crewmate can think. */
	waking = $state(false);
	/** The four looks the look step deals (empty before it). */
	looks = $state<CrewmateLook[]>([]);
	/** The look being tried on (hover or focus on the look step): shown on the face, never part of the draft. */
	preview = $state<CrewmateLook | null>(null);
	/** Bumped when the face puts something on or wakes up (it hops). */
	react = $state<{ n: number; part: EquipPart }>({ n: 0, part: "kit" });
	/** Bumped when an answer lands: the face nods. */
	nod = $state(0);
	/** Bumped when the crewmate is born: the face cheers. */
	cheer = $state(0);
	/** Bumped when a write-in option was picked: the text box takes the cursor. */
	focusInput = $state(0);

	private readonly seed: RecruitSeed;
	private readonly existing?: Crewmate;
	private ide: readonly IdeProject[];
	private timing: RecruitTiming;
	/** Why the project the click named could not be used; says it when the project question comes. */
	private projectHint = "";
	private projectDirty = false;
	/** How many times Shuffle was pressed at the look step. */
	private lookRound = 0;
	/** What the answer being taken gave besides what was asked: the reaction is about the news. */
	private gave = { name: false, project: false };
	/** The person left the name to Atlas in this answer: the reaction says which one it took. */
	private picked = false;
	private disposed = false;
	/** A panel shows this conversation: a crewmate born while nobody looks does not take the person to its chat. */
	shown = true;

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
		this.timing = {
			typingMs: calm(timing.typingMs ?? 500),
			helloMs: calm(timing.helloMs ?? 1100),
			turnMs: timing.turnMs ?? TURN_WAIT_MS,
		};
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

	/** The look the big face wears: the one being tried on, else the one picked. */
	get faceLook(): CrewmateLook {
		return this.preview ?? this.draft.look;
	}

	/** The project the click that opened it was on. */
	get projectPath(): string | undefined {
		return this.seed.project?.path;
	}

	/** Answered, not yet a crewmate and not thrown away: leaving the panel must keep it. */
	get resumable(): boolean {
		return !this.disposed && !this.hello && this.messages.some((x) => x.kind === "user");
	}

	/** Leaving the panel keeps this conversation: it has answers, or words typed and not sent yet. */
	get held(): boolean {
		return this.resumable || (!this.disposed && !this.hello && this.input.trim() !== "");
	}

	/** Stop waiting: a thrown-away conversation must not go on to open a chat. */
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
		const known = crew.servers.find((h) => h.key === this.hostKey);
		// Only a server whose read failed is offline. One still connecting (its tunnel coming up) is read: the engine check
		// goes over SSH, not the tunnel. This computer's read fails until it hosts crewmates, so it is not asked.
		if (!force && this.hostKey && known && crew.connOf(known) === "unreachable") {
			this.unreachable = m.crew_recruit_unreachable_offline();
			return;
		}
		// Reading the server takes seconds over SSH: the crewmate is asleep and typing from the first frame, never an empty
		// panel; it wakes up when an engine is ready.
		this.typing = true;
		this.waking = true;
		let ready: string[];
		try {
			await crew.loadPolicy(this.hostKey).catch(() => {});
			ready = await this.enginesOf(this.hostKey);
		} catch (e) {
			if (this.disposed) return;
			this.typing = false;
			this.waking = false;
			this.unreachable = errText(e);
			return;
		}
		if (this.disposed) return;
		if (!ready.length) {
			this.typing = false;
			this.waking = false;
			// The onboarding sets a server up; on this computer there is only a sign-in to do.
			if (this.hostKey) this.noEngine = true;
			else this.unreachable = m.crew_recruit_here_no_engine();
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
		// It wakes up (a hop) and greets: the greeting is the job question itself.
		this.waking = false;
		this.react = { n: this.react.n + 1, part: "eyes" };
		await this.ask("role");
	}

	/**
	 * The engines a crewmate could run on at `key`, without changing anything there. A computer that does not host
	 * crewmates yet cannot say which are signed in: what is installed on it is offered, and Create checks.
	 */
	private async enginesOf(key: string): Promise<string[]> {
		try {
			return await readyEngines(key);
		} catch (e) {
			if (key !== "") throw e;
			return BUILTIN_AGENTS.filter((a) => agents.list.some((x) => x.id === a.id && x.installed)).map(
				(a) => a.id,
			);
		}
	}

	/** The last press on Recruit found the engine not ready: what hostd kept of it is old by the next press. */
	private askAgain = false;

	/** This computer hosts crewmates from the press on Create (`crew_host_start`): nothing to install. */
	private async hostHere(): Promise<void> {
		await hostCall("crew_host_start", {});
		await crew.refreshHost("");
		// Only the one it will run on: another that takes 20 s to answer would hold the form on "Recruiting…".
		const engine = this.draft.agent;
		let state = await stateHere(engine, this.askAgain);
		// Kept from before the person signed in, maybe. One that did not answer is not asked twice: it takes 20 s.
		if (state === "needs_signin" && !this.askAgain) state = await stateHere(engine, true);
		this.askAgain = state !== "signed_in";
		if (!this.askAgain) return;
		const agent = builtinAgent(engine)?.label ?? engine;
		throw new Error(
			state === "needs_signin"
				? m.crew_recruit_here_signed_out({ agent })
				: m.crew_recruit_here_silent({ agent }),
		);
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
			looks: this.looks,
		});
	}

	/** `say`: the crewmate's own words (the engine's), shown instead of the canned question text. */
	private async ask(step: RecruitStep, say?: string): Promise<void> {
		this.step = step;
		this.question = null;
		this.typing = true;
		await this.wait(this.timing.typingMs);
		if (this.disposed) return;
		this.typing = false;
		if (step === "look") this.looks = lookChoices(this.faceSeed, this.draft.roleKey, this.lookRound);
		const q = this.buildQuestion(step);
		this.question = say ? { ...q, text: say } : q;
		if (step === "project") {
			this.inputError = this.projectHint;
			this.projectHint = "";
		}
	}

	/** "Shuffle": the look step deals four new looks. */
	shuffleLooks(): void {
		if (this.question?.step !== "look" || this.busy) return;
		this.lookRound++;
		this.preview = null;
		this.looks = lookChoices(this.faceSeed, this.draft.roleKey, this.lookRound);
		this.question = { ...this.buildQuestion("look"), text: this.question.text };
	}

	/** Try look `i` on the big face (hover or focus), or take it off again with null. The draft is not touched. */
	tryLook(i: number | null): void {
		this.preview = (i === null ? null : this.looks[i]) ?? null;
	}

	/** Where the conversation goes after `step`, given what is settled. */
	private nextAfter(step: RecruitStep): RecruitStep {
		return nextStep(step, { project: this.draft.project !== null, name: this.draft.name !== "" });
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
		this.gave = { name: false, project: false };
		this.picked = false;
		try {
			const typed = a.option ? "" : (a.text ?? "").trim();
			if (typed && q.step !== "offer" && intentOf(typed) === "question")
				return await this.askedBack(q, typed);
			const shown = await this.take(q, a);
			if (shown === null) return;
			this.preview = null;
			this.messages.push({ kind: "crewmate", text: q.text }, { kind: "user", text: shown });
			this.input = "";
			// The instant read is done (the draft is filled): the face nods, then the crewmate answers.
			this.nod++;
			// Words at the look step (it takes no typing) are understood, and the look is still to pick.
			const next = q.step === "look" && !a.option ? "look" : this.nextAfter(q.step);
			await this.reply(q.step, next);
		} finally {
			this.busy = false;
		}
	}

	/**
	 * The person asked instead of answering: the engine answers when the server lets it speak, else the crewmate says it
	 * will talk once set up, and the same question stays. Nothing typed goes into the draft.
	 */
	private async askedBack(q: RecruitQuestion, text: string): Promise<void> {
		this.messages.push({ kind: "crewmate", text: q.text }, { kind: "user", text });
		this.input = "";
		this.question = null;
		this.typing = true;
		const turn = await this.engineTurn(q.step);
		if (this.disposed) return;
		this.typing = false;
		this.messages.push({ kind: "crewmate", text: turn?.say ?? m.crew_recruit_react_question() });
		this.question = q;
	}

	/**
	 * What the crewmate says after an answer to `asked`, then the question for `next`: the engine's words when the server
	 * lets it speak and it does in time, else a canned reaction and the canned question.
	 */
	private async reply(asked: RecruitStep, next: RecruitStep): Promise<void> {
		this.step = next;
		this.question = null;
		this.typing = true;
		// A name Atlas picked is said by the canned line: the engine's words may not name it.
		const turn = this.picked ? null : await this.engineTurn(next);
		if (this.disposed) return;
		if (!turn) {
			this.messages.push({ kind: "crewmate", text: this.reactionTo(asked) });
			await this.ask(next);
			return;
		}
		this.takeTurn(turn);
		const step = next === asked ? asked : this.nextAfter(asked);
		// The engine asks for the job and the name in its own words; the project and the look are picked on the screen
		// and it is told never to ask for them, so there its words are its reaction and the screen's question follows.
		if (step === "role" || step === "name") return this.ask(step, turn.say);
		this.messages.push({ kind: "crewmate", text: turn.say });
		await this.ask(step);
	}

	/** The canned reaction to the answer just taken, in the crewmate's voice (one of several, from the recruit's seed). */
	private reactionTo(asked: RecruitStep): string {
		const d = this.draft;
		const seed = `${this.faceSeed}:${this.messages.length}`;
		if (this.picked) return m.crew_recruit_react_picked_name({ name: d.name });
		if (this.gave.name || asked === "name") return reaction("name", seed, { name: d.name });
		if (this.gave.project || asked === "project")
			return d.project
				? reaction("project", seed, { project: projectLabel(d.project) })
				: reaction("projectNone", seed);
		return reaction(asked === "look" ? "look" : "role", seed);
	}

	/**
	 * Ask the server's engine to speak as the crewmate (`crew_recruit_turn`): the whole visible conversation, what is
	 * settled and what is asked next. Null when it cannot (no capability, an engine the server refused), fails, or is late
	 * (a reply after `turnMs` is ignored): the caller falls back to the canned words. The error is never shown.
	 */
	/** The engines this server refused to speak through: not asked again in this recruit. */
	private readonly mute = new Set<string>();

	private async engineTurn(asking: RecruitStep): Promise<TurnReply | null> {
		const d = this.draft;
		if (
			this.existing ||
			!crew.servers.find((h) => h.key === this.hostKey)?.recruitTurnCap ||
			this.mute.has(d.agent)
		)
			return null;
		const call = invokeHost("crew_recruit_turn", {
			...(this.hostKey ? { host: this.hostKey } : {}),
			agent: d.agent,
			locale: appLocale(),
			asking: asking === "offer" ? "free" : asking,
			draft: {
				...(d.name ? { name: d.name } : {}),
				...(d.role ? { role: d.role } : {}),
				...(d.project ? { project: projectLabel(d.project) } : {}),
			},
			history: this.messages.map((x) => ({
				from: x.kind === "user" ? "person" : "crewmate",
				text: x.text,
			})),
		}).then(parseTurnReply);
		let timer: ReturnType<typeof setTimeout> | undefined;
		const late = new Promise<null>(
			(resolve) => (timer = setTimeout(() => resolve(null), this.timing.turnMs)),
		);
		try {
			return await Promise.race([call, late]);
		} catch (e) {
			if (refusedEngine(e)) this.mute.add(d.agent);
			console.debug("crew_recruit_turn failed", e);
			return null;
		} finally {
			clearTimeout(timer);
		}
	}

	/** What the engine settled besides its words: a name and a job, only into empty fields and only if valid. */
	private takeTurn(turn: TurnReply): void {
		const d = this.draft;
		if (turn.name && !d.name) {
			const name = validName(turn.name);
			if (name && !nameTaken(name, this.takenNames)) d.name = name;
		}
		if (turn.role && !d.role.trim() && charCount(turn.role) <= ROLE_MAX) {
			d.roleKey = "other";
			d.role = turn.role;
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
		const aside = option ? undefined : this.takeAside(q, text);
		if (aside !== undefined) return aside;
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
			case "name":
				return this.takeName(text);
			case "look": {
				if (option) {
					const look = this.looks[Number(option.id.slice("look:".length))];
					if (!look) return null;
					d.look = { ...look };
					this.react = { n: this.react.n + 1, part: "kit" };
					return option.title;
				}
				// The step takes no typing, but a person who types anyway is understood: what the words give fills what is
				// still empty, and the look is still to pick.
				if (!text) return null;
				await this.takeExtras(understand(text), "look");
				return this.gave.name || this.gave.project ? text : null;
			}
			case "offer":
				return null;
		}
	}

	/**
	 * Typed words that are no answer. "Tanto faz" at the name question takes the first name on offer; anywhere else there
	 * is nothing to take for the person, and neither a "you choose" nor a greeting is a job or a project. Undefined when
	 * `text` is to be read as an answer to `q`.
	 */
	private takeAside(q: RecruitQuestion, text: string): string | null | undefined {
		const intent = intentOf(text);
		if (intent === "pass" && q.step === "name") {
			const name = q.chips?.[0];
			if (name) {
				this.draft.name = name;
				this.picked = true;
				return text;
			}
		}
		if (text && (intent === "pass" || (intent === "greeting" && q.step !== "name")))
			return this.refuse(m.crew_recruit_error_pick());
		return undefined;
	}

	/** The answer to the name question, read as a person wrote it. */
	private async takeName(text: string): Promise<string | null> {
		if (!text) return null;
		// "Você é o Carlos" is Carlos, "nome: Nina" is Nina; a sentence with no name in it is asked again, never taken
		// whole as the name.
		const u = nameFrom(text);
		if (!u?.name)
			return this.refuse(m.crew_recruit_error_name_none({ example: this.question?.chips?.[0] ?? "Nami" }));
		const name = validName(u.name);
		if (!name) return this.refuse(m.crew_recruit_error_name());
		if (nameTaken(name, this.takenNames)) return this.refuse(m.crew_recruit_error_name_taken({ name }));
		this.draft.name = name;
		await this.takeExtras(u, "name");
		return text;
	}

	/**
	 * What a sentence gave besides the answer to the question (`asked`): the name, the job, a project. Each is taken when
	 * it is valid and not already settled; `gave` remembers what was news, for the crewmate's reaction.
	 */
	private async takeExtras(u: Understood, asked: "role" | "name" | "look"): Promise<void> {
		const d = this.draft;
		if (u.name && !d.name) {
			const name = validName(u.name);
			if (name && !nameTaken(name, this.takenNames)) {
				d.name = name;
				this.gave.name = true;
			}
		}
		if (asked === "name" && u.role) {
			d.roleKey = "other";
			d.role = u.role.slice(0, ROLE_MAX);
			this.dress();
		}
		if (u.project && !d.project) {
			const r = await this.checkProject(u.project);
			if (r.ok) {
				d.project = r.project;
				this.gave.project = true;
			}
		}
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
		this.error = "";
		return true;
	}

	setRole(raw: string): boolean {
		const role = raw.trim();
		if (charCount(role) > ROLE_MAX || (!role && this.kind === "new")) return false;
		this.draft.role = role;
		this.error = "";
		return true;
	}

	/** Change the project; the error to show, "" when taken. An empty one clears it (a crewmate cannot lose its project). */
	async setProject(raw: string): Promise<string> {
		if (!raw.trim()) {
			if (this.kind === "new") this.draft.project = null;
			this.error = "";
			return "";
		}
		this.busy = true;
		try {
			const r = await this.checkProject(raw);
			if (!r.ok) return r.error;
			this.draft.project = r.project;
			this.projectDirty = true;
			this.error = "";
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
			const ready = await this.enginesOf(key);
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
			// A folder of this computer is real here, and asking would need it to host already.
			if (key !== "" && p?.kind === "path" && p.path && !(await this.checkProject(p.path)).ok) {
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

	/** A refusal of the last Recruit (`error`) is about the offer as it was: any change to the offer takes it away. */
	setMode(mode: RecruitDraft["mode"]) {
		this.draft.mode = mode;
		this.error = "";
	}

	setEngine(id: string) {
		this.error = "";
		this.draft.agent = id;
		if (!this.canAsk) this.draft.mode = "bypass";
	}

	setLook(look: CrewmateLook) {
		this.error = "";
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
			if (this.hostKey === "") await this.hostHere();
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
			// Born: the face cheers before the chat opens.
			this.cheer++;
			this.hello = true;
			await this.wait(this.timing.helloMs);
			if (this.shown && !this.disposed) await crewNav.openChat(this.hostKey, id);
		} catch (e) {
			this.hello = false;
			this.error = m.crew_recruit_error_create({ reason: errText(e) });
		} finally {
			this.busy = false;
		}
	}
}
