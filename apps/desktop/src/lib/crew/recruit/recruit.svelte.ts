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
import { BUILTIN_AGENTS, builtinAgent } from "#lib/agentRegistry.ts";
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
	readProject,
	roleText,
	ROLE_MAX,
	validName,
	readsLikeInstructions,
	type RecruitQuestion,
	type RecruitStep,
	type RoleKey,
} from "#lib/crew/crewSetup.ts";
import { phaseFromCheck, type AgentCheck } from "#lib/crew/onboarding/engines.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { reducedMotion } from "#lib/crew/motion.ts";
import { defaultLook, normalizeLook, randomLook, type CrewmateLook } from "#lib/crew/look.ts";
import { modeOf, selectableModes } from "#lib/crew/permissionMode.ts";
import { projectForServer, projectName, type CrewmateProjectRef } from "#lib/crew/projectRef.ts";
import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
import { hostCall } from "#lib/host.ts";
import { m } from "#lib/i18n/m.ts";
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

/** The engines `hostKey` has installed and signed in, in display order (`crew_agent_check`, as the onboarding asks). */
async function readyEngines(hostKey: string): Promise<string[]> {
	const checks = await Promise.all(
		BUILTIN_AGENTS.map((a) =>
			invoke<AgentCheck>("crew_agent_check", { hostKey, agentId: a.id })
				.then((r) => phaseFromCheck(r) === "ready")
				.catch(() => false),
		),
	);
	return BUILTIN_AGENTS.filter((_, i) => checks[i]).map((a) => a.id);
}

export class RecruitFlow {
	/** Seeds the face (its blinking and glances) and the look until the crewmate has an id of its own. */
	readonly faceSeed = crypto.randomUUID();
	readonly hostKey: string;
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

	/** Read what the server offers, then greet and ask the first question. Nothing is created. */
	async init(): Promise<void> {
		if (this.existing) return;
		// Reading the server takes seconds over SSH: the crewmate is typing from the first frame, never an empty panel.
		this.typing = true;
		await crew.loadPolicy(this.hostKey).catch(() => {});
		const ready = await readyEngines(this.hostKey);
		if (this.disposed) return;
		if (!ready.length) {
			this.typing = false;
			this.noEngine = true;
			return;
		}
		this.engines = ready.map((id) => ({ id, label: builtinAgent(id)?.label ?? id }));
		const usual = crew.servers.find((h) => h.key === this.hostKey)?.crewmates.find((c) => c.agent)?.agent;
		this.draft.agent = pickEngine(ready, this.seed.agent, usual);
		this.draft.mode = this.canAsk ? crew.policyOf(this.hostKey).default_approval : "bypass";
		if (this.seed.project) {
			const r = await this.fromLocal(this.seed.project);
			if (r.ok) this.draft.project = r.project;
			else this.projectHint = r.error;
		}
		if (this.disposed) return;
		this.messages.push({ kind: "crewmate", text: m.crew_recruit_greeting() });
		await this.ask("role");
	}

	private async ask(step: RecruitStep): Promise<void> {
		this.step = step;
		this.question = null;
		this.typing = true;
		await this.wait(this.timing.typingMs);
		if (this.disposed) return;
		this.typing = false;
		this.question = getQuestion(step, {
			role: this.draft.roleKey,
			taken: crew.servers.find((h) => h.key === this.hostKey)?.crewmates.map((c) => c.name) ?? [],
			ideProjects: this.ide.map((p) => p.name),
			engines: this.engines,
			modes: this.modes,
		});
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
		try {
			const shown = await this.take(q, a);
			if (shown === null) return;
			this.messages.push({ kind: "crewmate", text: q.text }, { kind: "user", text: shown });
			this.input = "";
			const next = nextStep(q.step, {
				project: this.draft.project !== null,
				engines: this.engines.length,
				canAsk: this.canAsk,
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
					if (charCount(text) > ROLE_MAX) return this.refuse(m.crew_recruit_error_role_long());
					d.roleKey = "other";
					d.role = text;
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
				const r = ide ? await this.fromLocal(ide) : await this.checkProject(text);
				if (!r.ok) return this.refuse(r.error);
				d.project = r.project;
				return projectLabel(r.project);
			}
			case "name": {
				const name = validName(text);
				if (!name) return text ? this.refuse(m.crew_recruit_error_name()) : null;
				if (readsLikeInstructions(name)) return this.refuse(m.crew_recruit_error_name_sentence());
				d.name = name;
				return name;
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

	/**
	 * A typed project: a git URL by its shape (the server clones it when the crewmate first works), or an absolute
	 * folder, which must exist on the crew server now.
	 */
	async checkProject(raw: string): Promise<Check> {
		const read = readProject(raw);
		if (!read.ok) {
			return {
				ok: false,
				error:
					read.reason === "empty"
						? m.crew_recruit_error_project_empty()
						: m.crew_recruit_error_project_relative(),
			};
		}
		if (read.project.kind === "git") return read;
		const path = read.project.path ?? "";
		try {
			const stat = await hostCall<{ kind: string }>("fs_stat", {
				...(this.hostKey ? { host: this.hostKey } : {}),
				path,
			});
			return stat.kind === "file"
				? { ok: false, error: m.crew_recruit_error_project_not_folder({ path }) }
				: read;
		} catch (e) {
			return { ok: false, error: m.crew_recruit_error_project_missing({ path, reason: errText(e) }) };
		}
	}

	// ─── the offer ────────────────────────────────────────────────────────────

	/** Edit a field of the offer; false (nothing changed) when hostd would refuse it. */
	setName(raw: string): boolean {
		const name = validName(raw);
		if (name) this.draft.name = name;
		return name !== null;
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
