// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * The pure half of recruiting: what each role stores and wears, which names are suggested, how a typed project is
 * read, and which steps a conversation skips.
 */
import "../../../test/setup.ts";
import { describe, expect, it } from "bun:test";
import { inLocale } from "../../../test/locale.ts";
import { defaultLook } from "./look.ts";
import {
	NAME_MAX,
	canAskFirst,
	dressedFor,
	getQuestion,
	lookChoices,
	nameSuggestions,
	nextStep,
	pickEngine,
	projectLabel,
	reaction,
	readProject,
	roleText,
	validName,
} from "./crewSetup.ts";

const ctx = {
	role: null,
	taken: [],
	ideProjects: [],
};

describe("the stored role never depends on the language", () => {
	it("is the English text of the button, whatever language the person reads", async () => {
		const pt = await inLocale("pt-BR", () => ({
			review: roleText("review"),
			ci: roleText("ci"),
			changelog: roleText("changelog"),
			shown: getQuestion("role", ctx).options[0].title,
		}));
		expect(pt.review).toBe("Review every PR");
		expect(pt.ci).toBe("Fix failing CI");
		expect(pt.changelog).toBe("Write the changelog");
		// ...while the button itself reads in the person's language.
		expect(pt.shown).not.toBe("Review every PR");
	});
});

describe("a role dresses the crewmate", () => {
	it("puts the role's kit on and keeps its colour and eyes", () => {
		const look = { ...defaultLook("x"), color: "#ec4899", eyes: "dots" };
		const reviewer = dressedFor(look, "review");
		expect(reviewer).toMatchObject({
			color: "#ec4899",
			eyes: "dots",
			tool: "magnifier",
			face: "round-glasses",
		});
		expect(dressedFor(look, "ci")).toMatchObject({ tool: "wrench", outfit: "apron" });
		expect(dressedFor(look, "changelog")).toMatchObject({ tool: "quill" });
	});

	it("keeps the look for 'something else' (the person's own words) and before a role is picked", () => {
		const look = defaultLook("x");
		expect(dressedFor(look, "other")).toBe(look);
		expect(dressedFor(look, null)).toBe(look);
	});
});

describe("name suggestions", () => {
	it("are crew names, never project names, and the ones that fit the job come first", () => {
		const review = nameSuggestions("review");
		expect(review).toEqual(["Zoro", "Robin", "Nami"]);
		expect(nameSuggestions("ci")[0]).toBe("Chopper");
		const q = getQuestion("name", { ...ctx, role: "ci", ideProjects: ["atlas-wt-crew-ui", "portal"] });
		expect(q.chips).not.toContain("atlas-wt-crew-ui");
		expect(q.chips[0]).toBe("Chopper");
	});

	it("skip a name a crewmate on the server already has, ignoring case, and fill up from the crew", () => {
		const s = nameSuggestions("review", ["zoro", " Robin "]);
		expect(s).toEqual(["Nami", "Usopp", "Sanji"]);
	});
});

// The name question is answered with sentences too ("Você é o Carlos e vai revisar os PRs do atlas"): a box cut at the
// 40 characters of a name sent "…os PRs do" and lost the rest. The limit is the name's, checked on the name read from it.
describe("the name question's box", () => {
	it("takes a sentence longer than a name", () => {
		const q = getQuestion("name", { ...ctx, role: "review" });
		expect(q.input.max).toBeGreaterThan(80);
	});
});

describe("a name hostd accepts", () => {
	it("is trimmed and takes 1 to 40 characters, counted as characters, not UTF-16 units", () => {
		expect(validName("  Nami ")).toBe("Nami");
		expect(validName("   ")).toBeNull();
		expect(validName("x".repeat(NAME_MAX))).not.toBeNull();
		expect(validName("x".repeat(NAME_MAX + 1))).toBeNull();
		expect(validName("\u{1F600}".repeat(NAME_MAX))).not.toBeNull();
	});
});

describe("reading a typed project", () => {
	it("takes git URLs of every common shape and names them by their repository", () => {
		for (const url of [
			"https://github.com/codeatlasdev/atlas",
			"https://github.com/codeatlasdev/atlas.git",
			"ssh://git@host/team/atlas.git",
			"git@github.com:codeatlasdev/atlas.git",
		]) {
			const r = readProject(` ${url} `);
			expect(r.ok).toBe(true);
			expect(r.project).toMatchObject({ kind: "git", name: "atlas", url });
		}
		expect(projectLabel(readProject("https://github.com/codeatlasdev/atlas.git").project)).toBe(
			"codeatlasdev/atlas",
		);
	});

	it("takes an absolute folder, and refuses a relative or ~ path the crew server would never resolve", () => {
		expect(readProject("/srv/work/atlas/").project).toMatchObject({
			kind: "path",
			path: "/srv/work/atlas/",
			name: "atlas",
		});
		expect(readProject("atlas")).toEqual({ ok: false, reason: "relative" });
		expect(readProject("~/atlas")).toEqual({ ok: false, reason: "relative" });
		expect(readProject("   ")).toEqual({ ok: false, reason: "empty" });
	});
});

describe("which steps a conversation skips", () => {
	const have = { project: false };

	// The engine and the mode are never asked: they start on the server's defaults and stay editable on the offer.
	it("asks role, project, name and look, and then offers", () => {
		const seen = [];
		let step = "role";
		while (step !== "offer") {
			seen.push(step);
			step = nextStep(step, have);
		}
		expect(seen).toEqual(["role", "project", "name", "look"]);
	});

	it("skips a project the click brought and a name an earlier answer gave, but never the look", () => {
		expect(nextStep("role", { project: true })).toBe("name");
		expect(nextStep("role", { project: true, name: true })).toBe("look");
		expect(nextStep("project", { project: false, name: true })).toBe("look");
		expect(nextStep("look", { project: false })).toBe("offer");
	});
});

describe("the look step", () => {
	it("deals four looks in four colours, dressed for the job, the same ones for the same recruit", () => {
		const looks = lookChoices("recruit-1", "review");
		expect(looks).toHaveLength(4);
		expect(new Set(looks.map((l) => l.color)).size).toBe(4);
		for (const l of looks) expect(l).toMatchObject({ tool: "magnifier", face: "round-glasses" });
		expect(lookChoices("recruit-1", "review")).toEqual(looks);
		expect(lookChoices("recruit-2", "review").map((l) => l.color)).not.toEqual(looks.map((l) => l.color));
	});

	it("leaves the pieces to the seed for a job in the person's own words, still four colours", () => {
		const looks = lookChoices("recruit-1", "other");
		expect(new Set(looks.map((l) => l.color)).size).toBe(4);
		expect(new Set(looks.map((l) => JSON.stringify([l.hat, l.tool, l.outfit, l.face]))).size).toBeGreaterThan(
			1,
		);
	});

	it("Shuffle changes every one of the four, round after round", () => {
		let before = lookChoices("recruit-1", "ci", 0);
		for (let round = 1; round < 20; round++) {
			const after = lookChoices("recruit-1", "ci", round);
			after.forEach((l, i) => {
				expect(l.color, `round ${round}, look ${i}`).not.toBe(before[i].color);
				expect(l.eyes, `round ${round}, look ${i}`).not.toBe(before[i].eyes);
			});
			before = after;
		}
	});

	it("is a question with four named options and no text box", () => {
		const q = getQuestion("look", { ...ctx, looks: lookChoices("recruit-1", "ci") });
		expect(q.options.map((o) => o.id)).toEqual(["look:0", "look:1", "look:2", "look:3"]);
		expect(q.looks).toHaveLength(4);
		expect(q.input).toBeUndefined();
	});
});

describe("the crewmate answers in its own voice", () => {
	it("says the same line for the same seed and has several lines to rotate through", () => {
		expect(reaction("name", "s1", { name: "Carlos" })).toBe(reaction("name", "s1", { name: "Carlos" }));
		for (const kind of ["role", "name", "project", "look"]) {
			const lines = new Set(
				Array.from({ length: 40 }, (_, i) =>
					reaction(kind, `seed${i}`, { name: "Carlos", project: "me/atlas" }),
				),
			);
			expect(lines.size, kind).toBeGreaterThan(1);
		}
		expect(reaction("name", "s1", { name: "Carlos" })).toContain("Carlos");
		expect(reaction("project", "s1", { project: "me/atlas" })).toContain("me/atlas");
	});

	it("speaks first person, in the person's language", async () => {
		const pt = await inLocale("pt-BR", () => ({
			role: getQuestion("role", ctx).text,
			name: getQuestion("name", ctx).text,
			look: getQuestion("look", { ...ctx, looks: [] }).text,
			project: getQuestion("project", ctx).text,
		}));
		expect(pt).toEqual({
			role: "Oi! Vou entrar na sua crew. O que eu vou fazer?",
			name: "E como você quer me chamar?",
			look: "Que tal eu ser assim? Escolhe um visual.",
			project: "Em qual projeto eu trabalho?",
		});
	});
});

describe("engines", () => {
	it("starts on the engine the click named, else the server's usual one, else the first ready, only if ready", () => {
		expect(pickEngine(["omp", "claude"], "claude", "omp")).toBe("claude");
		expect(pickEngine(["omp", "claude"], "codex", "claude")).toBe("claude");
		expect(pickEngine(["omp", "claude"], undefined, undefined)).toBe("omp");
		expect(pickEngine([])).toBe("");
	});

	it("lets every built-in engine ask first (a gated one asks through hostd's hook), so its mode is the person's", () => {
		for (const id of ["omp", "claude", "codex", "opencode"]) expect(canAskFirst(id)).toBe(true);
	});
});
