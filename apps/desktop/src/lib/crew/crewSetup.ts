/**
 * The pure half of recruiting a crewmate: the questions in the order they are asked, what each answer means, the
 * role text that is stored, the look a role dresses the crewmate in, the names that fit a role and how a typed
 * project is read. No Svelte, no Tauri, no store; `recruit/recruit.svelte.ts` drives it and `recruit/` renders it.
 *
 * Steps: role -> project -> name -> look -> offer. A step the answers already settle is skipped (a project that came
 * with the click, a name the first answer gave). The engine and the mode are never asked: they start on the server's
 * defaults and stay editable on the offer.
 *
 * The words are catalog messages built by functions that read them when the conversation renders (the language can
 * change while a recruit is open). What is stored on the crewmate never depends on the language: the role a button
 * stands for is stored in English, the person's own words as typed.
 */
import { builtinAgent } from "#lib/agentRegistry.ts";
import { CREWMATE_COLORS, EYE_STYLES, randomLook, type CrewmateLook } from "#lib/crew/look.ts";
import { ROLE_KITS } from "#lib/crew/lookLabels.ts";
import { baseName, type CrewmateProjectRef } from "#lib/crew/projectRef.ts";
import { m } from "#lib/i18n/m.ts";

export type RecruitStep = "role" | "project" | "name" | "look" | "offer";

/** The limits hostd enforces (`valid_name`, `check_role`): the composer shows them before hostd has to refuse. */
export const NAME_MAX = 40;
export const ROLE_MAX = 2000;
/** How long an answer to the name question can be: a name, or a sentence that says it and the job. */
const SENTENCE_MAX = 300;

// ─── roles ────────────────────────────────────────────────────────────────────

/** A job a button stands for; `other` is the person's own description. */
export type RoleKey = "review" | "ci" | "changelog" | "other";

/** What a role button stores: English, whatever language the person reads, because the agent reads it. */
export function roleText(key: Exclude<RoleKey, "other">): string {
	const en = { locale: "en" } as const;
	switch (key) {
		case "review":
			return m.crew_workspace_setup_role_review_title({}, en);
		case "ci":
			return m.crew_workspace_setup_role_ci_title({}, en);
		case "changelog":
			return m.crew_workspace_setup_role_changelog_title({}, en);
	}
}

/** Which button a stored role came from (its English text, as `roleText` wrote it); `other` for the person's own words. */
export function roleKeyOf(role: string): RoleKey {
	const text = role.trim();
	for (const key of ["review", "ci", "changelog"] as const) if (text === roleText(key)) return key;
	return "other";
}

/** The kit of ROLE_KITS a role dresses the crewmate in; "something else" keeps the look it has. */
const KIT_OF: Record<Exclude<RoleKey, "other">, string> = {
	review: "reviewer",
	ci: "fixer",
	changelog: "scribe",
};

/** `look` wearing the kit of `role` (hat, tool, outfit, eyewear; colour and eyes stay). */
export function dressedFor(look: CrewmateLook, role: RoleKey | null): CrewmateLook {
	if (!role || role === "other") return look;
	const kit = ROLE_KITS.find((k) => k.id === KIT_OF[role])?.kit;
	return kit ? { ...look, ...kit } : look;
}

// ─── seeds ────────────────────────────────────────────────────────────────────

/** FNV-1a of a string: the one number every deterministic pick below starts from. */
function hashOf(seed: string): number {
	let h = 2166136261;
	for (const c of seed) h = Math.imul(h ^ c.codePointAt(0)!, 16777619);
	return h >>> 0;
}

/** A seeded random source in [0, 1) (mulberry32): the same seed deals the same cards. */
function rng(seed: string): () => number {
	let a = hashOf(seed);
	return () => {
		a = (a + 0x6d2b79f5) >>> 0;
		let t = a;
		t = Math.imul(t ^ (t >>> 15), t | 1);
		t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
		return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
	};
}

function shuffled<T>(items: readonly T[], rand: () => number): T[] {
	const out = [...items];
	for (let i = out.length - 1; i > 0; i--) {
		const j = Math.floor(rand() * (i + 1));
		[out[i], out[j]] = [out[j], out[i]];
	}
	return out;
}

// ─── looks ────────────────────────────────────────────────────────────────────

const BARE: CrewmateLook = {
	color: "",
	eyes: "round",
	hat: "none",
	tool: "none",
	outfit: "none",
	face: "none",
};

/** How many looks the look step deals. */
export const LOOK_CHOICES = 4;

/**
 * The looks the crewmate tries on at the look step: dressed for the job, each in its own colour, the same for one recruit
 * `seed` and `round` (how many times Shuffle was pressed). A round never repeats the colour or the eyes of the same
 * position of the round before.
 */
export function lookChoices(
	seed: string,
	role: RoleKey | null,
	round = 0,
	count = LOOK_CHOICES,
): CrewmateLook[] {
	const rand = rng(`${seed}:looks`);
	const colors = shuffled(CREWMATE_COLORS, rand);
	const eyes = shuffled(EYE_STYLES, rand);
	return Array.from({ length: count }, (_, i) => {
		const n = round * count + i;
		// A job with a kit wears it; the person's own words leave the pieces to the seed.
		const pieces = !role || role === "other" ? randomLook(rng(`${seed}:look:${n}`)) : BARE;
		return dressedFor({ ...pieces, color: colors[n % colors.length], eyes: eyes[n % eyes.length] }, role);
	});
}

// ─── in character ─────────────────────────────────────────────────────────────

export type Reaction = "role" | "name" | "project" | "projectNone" | "look";

interface ReactionVars {
	name: string;
	project: string;
}

const REACTIONS: Record<Reaction, readonly ((v: ReactionVars) => string)[]> = {
	role: [
		() => m.crew_recruit_react_role_1(),
		() => m.crew_recruit_react_role_2(),
		() => m.crew_recruit_react_role_3(),
	],
	name: [
		(v) => m.crew_recruit_react_name_1({ name: v.name }),
		(v) => m.crew_recruit_react_name_2({ name: v.name }),
		(v) => m.crew_recruit_react_name_3({ name: v.name }),
	],
	project: [
		(v) => m.crew_recruit_react_project_1({ target: v.project }),
		(v) => m.crew_recruit_react_project_2({ target: v.project }),
		(v) => m.crew_recruit_react_project_3({ target: v.project }),
	],
	projectNone: [() => m.crew_recruit_react_project_none_1(), () => m.crew_recruit_react_project_none_2()],
	look: [
		() => m.crew_recruit_react_look_1(),
		() => m.crew_recruit_react_look_2(),
		() => m.crew_recruit_react_look_3(),
	],
};

/**
 * What the crewmate says when an answer lands and the server's engine has nothing to say: one of several lines for what
 * was just settled, picked from `seed` (the same seed says the same line, the next turn of a recruit uses another).
 */
export function reaction(kind: Reaction, seed: string, vars: Partial<ReactionVars> = {}): string {
	const lines = REACTIONS[kind];
	return lines[hashOf(`${seed}:${kind}`) % lines.length]({
		name: vars.name ?? "",
		project: vars.project ?? "",
	});
}

// ─── names ────────────────────────────────────────────────────────────────────

/** Straw Hat crew names and their friends, the suggestions of the name question ("Other names" goes round them). */
const CREW_NAMES = [
	"Nami",
	"Zoro",
	"Usopp",
	"Sanji",
	"Chopper",
	"Robin",
	"Franky",
	"Brook",
	"Jinbe",
	"Vivi",
	"Carrot",
	"Yamato",
] as const;

/** Whom a job suits, best fit first (the navigator reads maps and logs, the doctor patches what is broken). */
const FITS: Record<RoleKey, readonly string[]> = {
	review: ["Zoro", "Robin", "Nami"],
	ci: ["Chopper", "Franky", "Usopp"],
	changelog: ["Robin", "Brook", "Nami"],
	other: ["Nami", "Zoro", "Usopp"],
};

/**
 * `count` names for a job, the ones that fit first, never one a crewmate on this server already has. `round` is how many
 * times "Other names" was pressed: each press shows the next ones, going back round to the first.
 */
export function nameSuggestions(
	role: RoleKey | null,
	taken: readonly string[] = [],
	round = 0,
	count = 3,
): string[] {
	const used = new Set(taken.map((n) => n.trim().toLowerCase()));
	const pool = [...new Set([...FITS[role ?? "other"], ...CREW_NAMES])].filter(
		(n) => !used.has(n.toLowerCase()),
	);
	if (pool.length <= count) return pool;
	const start = (round * count) % pool.length;
	return Array.from({ length: count }, (_, i) => pool[(start + i) % pool.length]);
}

/** Whether `name` is already one of `taken` (the crewmates of the server), ignoring case and the space around it. */
export function nameTaken(name: string, taken: readonly string[]): boolean {
	const key = name.trim().toLowerCase();
	return taken.some((n) => n.trim().toLowerCase() === key);
}

/** The characters hostd counts (Unicode scalars, not UTF-16 units): an emoji is one. */
export const charCount = (s: string): number => [...s].length;

/** A name hostd accepts: trimmed, 1 to 40 characters. */
export function validName(raw: string): string | null {
	const name = raw.trim();
	return name && charCount(name) <= NAME_MAX ? name : null;
}

// ─── projects ─────────────────────────────────────────────────────────────────

export type ProjectRead =
	{ ok: true; project: CrewmateProjectRef } | { ok: false; reason: "empty" | "relative" };

const GIT_URL = /^(https?|git|ssh):\/\/\S+$|^[\w.-]+@[\w.-]+:\S+$/;

/**
 * What a typed project is: a git URL (https, ssh, git, or scp-style), or an absolute folder on the crew server. A
 * relative or `~` path is neither: hostd does not expand it, so it would fail every task.
 */
export function readProject(raw: string): ProjectRead {
	const text = raw.trim();
	if (!text) return { ok: false, reason: "empty" };
	if (GIT_URL.test(text)) return { ok: true, project: { kind: "git", name: baseName(text), url: text } };
	if (text.startsWith("/")) return { ok: true, project: { kind: "path", name: baseName(text), path: text } };
	return { ok: false, reason: "relative" };
}

/** What a project reads as in a bubble or on the card: `owner/repo` for a GitHub URL, else the name it has. */
export function projectLabel(p: Pick<CrewmateProjectRef, "name"> & { url?: string }): string {
	return p.url?.replace(/^https?:\/\/github\.com\/|\.git$/g, "") ?? p.name;
}

// ─── engines and modes ────────────────────────────────────────────────────────

/** Whether the engine can pause a tool call and ask (hostd's `decides`): one that cannot runs in Bypass, unattended. */
export function canAskFirst(agentId: string): boolean {
	const a = builtinAgent(agentId);
	return !a || a.can_ask || a.gate != null;
}

/** The engine to start with: the one the click named, else the one the server's crewmates use, else the first ready. */
export function pickEngine(ready: readonly string[], named?: string, usual?: string): string {
	return [named, usual].find((id) => id && ready.includes(id)) ?? ready[0] ?? "";
}

// ─── the questions ────────────────────────────────────────────────────────────

export interface RecruitOption {
	id: string;
	title: string;
	subtitle?: string;
	/** Picking it asks the person to type the answer ("Something else"); it is never the answer itself. */
	write?: true;
}

export interface RecruitQuestion {
	step: RecruitStep;
	/** What the crewmate says. */
	text: string;
	options?: RecruitOption[];
	/** Name suggestions under the question. */
	chips?: string[];
	/** The looks the crewmate tries on (the look step); `options[i]` names `looks[i]`. */
	looks?: CrewmateLook[];
	/** The text box under the thread, when the question takes typing. */
	input?: { placeholder: string; max: number; multiline?: boolean };
}

export interface QuestionContext {
	role: RoleKey | null;
	/** Names the server's crewmates already have. */
	taken: readonly string[];
	/** How many times "Other names" was pressed at the name question. */
	nameRound?: number;
	/** The person's own projects, offered as answers. */
	ideProjects: readonly string[];
	/** The GitHub repositories (`owner/name`) the crew server can see, offered after them. */
	repos?: readonly string[];
	/** The looks dealt at the look step. */
	looks?: readonly CrewmateLook[];
}

/** Where `step` goes next, skipping a step the answers so far settle. */
export function nextStep(from: RecruitStep, have: { project: boolean; name?: boolean }): RecruitStep {
	const order: RecruitStep[] = ["role", "project", "name", "look", "offer"];
	const skipped = (s: RecruitStep) => (s === "project" && have.project) || (s === "name" && !!have.name);
	return order.slice(order.indexOf(from) + 1).find((s) => !skipped(s)) ?? "offer";
}

export const roleOptions = (): RecruitOption[] => [
	{
		id: "review",
		title: m.crew_workspace_setup_role_review_title(),
		subtitle: m.crew_workspace_setup_role_review_subtitle(),
	},
	{
		id: "ci",
		title: m.crew_workspace_setup_role_ci_title(),
		subtitle: m.crew_workspace_setup_role_ci_subtitle(),
	},
	{
		id: "changelog",
		title: m.crew_workspace_setup_role_changelog_title(),
		subtitle: m.crew_workspace_setup_role_changelog_subtitle(),
	},
	{
		id: "other",
		title: m.crew_workspace_setup_something_else(),
		subtitle: m.crew_workspace_setup_role_other_subtitle(),
		write: true,
	},
];

export function getQuestion(step: RecruitStep, ctx: QuestionContext): RecruitQuestion {
	switch (step) {
		case "role":
			return {
				step,
				text: m.crew_recruit_ask_role(),
				options: roleOptions(),
				input: { placeholder: m.crew_recruit_placeholder_role(), max: ROLE_MAX, multiline: true },
			};
		case "project":
			return {
				step,
				text: m.crew_recruit_ask_project(),
				options: [
					...ctx.ideProjects.map((name) => ({ id: `ide:${name}`, title: name })),
					...(ctx.repos ?? []).map((repo) => ({
						id: `repo:${repo}`,
						title: repo,
						subtitle: m.crew_recruit_project_repo_hint(),
					})),
					{
						id: "other",
						title: m.crew_workspace_setup_something_else(),
						subtitle: m.crew_workspace_setup_project_other_subtitle(),
						write: true,
					},
					{
						id: "none",
						title: m.crew_recruit_project_none(),
						subtitle: m.crew_recruit_project_none_hint(),
					},
				],
				input: { placeholder: m.crew_recruit_placeholder_project(), max: 500 },
			};
		case "name":
			return {
				step,
				text: m.crew_recruit_ask_name(),
				chips: nameSuggestions(ctx.role, ctx.taken, ctx.nameRound),
				// A sentence is an answer too ("Você é o Carlos e vai revisar…"): the box takes one; NAME_MAX is checked on the name read from it.
				input: { placeholder: m.crew_recruit_placeholder_name(), max: SENTENCE_MAX },
			};
		case "look":
			return {
				step,
				text: m.crew_recruit_ask_look(),
				looks: [...(ctx.looks ?? [])],
				options: (ctx.looks ?? []).map((_, i) => ({
					id: `look:${i}`,
					title: m.crew_recruit_look_option({ n: i + 1 }),
				})),
			};
		case "offer":
			return { step, text: m.crew_recruit_offer_intro() };
	}
}
