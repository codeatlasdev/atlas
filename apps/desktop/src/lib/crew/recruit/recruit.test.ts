// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Recruiting against a scripted Tauri boundary: the conversation holds every answer, a project the crew server cannot
 * open keeps its question answerable, Cancel creates nothing, and Recruit makes the one `crewmate_create` with every
 * field. A crewmate left at a setup step is finished with an update that clears the step. The crewmate speaks in its own
 * voice (`crew_recruit_turn`) when the server can, and the conversation never depends on it.
 */
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { tauriMock } from "../../../../test/tauri.ts";
import { inLocale } from "../../../../test/locale.ts";
import { until } from "../../../../test/until.ts";

const HOST = "ssh:atlas-crew@box";
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let hostFails: Record<string, string> = {};
let folders: Record<string, "dir" | "file"> = {};
let ready: string[] = ["omp"];
/** Servers whose engine check cannot connect (offline, VPN off): the check rejects instead of answering. */
let offline: Set<string> = new Set();
/** An engine of this computer whose status command never ends: whoever asks for it, or for all, waits. */
let silentEngine = "";
/** What this computer's hostd kept from the last time it asked claude, and what claude says when it is asked again. */
let claude = { kept: "signed_in", now: "signed_in" };
/** The git URLs the crew server can read; `ls-remote` of any other fails like a private repository. */
let readable = new Set<string>();
let repoList = "";
/** While set, every engine check waits for it: the check of a real server takes seconds over SSH. */
let checkGate: Promise<void> | null = null;
/** What `crew_recruit_turn` answers (a reply, or a throw to fail); null while a test has no engine to script. */
let turn: ((args: Record<string, unknown>) => unknown) | null = null;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name: string, a: Record<string, unknown> = {}) => {
		if (name === "crew_agent_check") {
			if (checkGate) await checkGate;
			if (offline.has(a.hostKey as string)) throw "ssh: connect to host box port 22: Operation timed out";
			return { installed: ready.includes(a.agentId), signed_in: ready.includes(a.agentId) };
		}
		if (name === "project_git_info")
			return { url: a.path === "/Users/me/atlas" ? "https://github.com/me/atlas.git" : null };
		if (name !== "host_call") return null;
		const { cmd, args } = a as { cmd: string; args: Record<string, unknown> };
		calls.push({ cmd, args });
		if (hostFails[cmd]) throw hostFails[cmd] instanceof Error ? hostFails[cmd] : new Error(hostFails[cmd]);
		if (cmd === "fs_stat") {
			const kind = folders[args.path as string];
			if (!kind) throw new Error(`${args.path}: No such file or directory`);
			return { kind, size: 0, mtime: 0 };
		}
		if (cmd === "crew_recruit_turn") return turn?.(args);
		if (cmd === "crew_engine_status" && silentEngine && (args.engine ?? silentEngine) === silentEngine)
			return Promise.withResolvers().promise;
		if (cmd === "crew_engine_status")
			return {
				engines: [
					{ engine: "claude", state: args.refresh ? (claude.kept = claude.now) : claude.kept },
					{ engine: "codex", state: "needs_signin" },
				],
			};
		if (cmd === "crewmate_create") return { id: "new1" };
		if (cmd === "exec") {
			const argv = args.argv as string[];
			if (argv[0] === "git")
				return readable.has(argv[4])
					? { code: 0, stdout: "", stderr: "", timed_out: false }
					: {
							code: 128,
							stdout: "",
							stderr: btoa("fatal: could not read Username for 'https://github.com'"),
							timed_out: false,
						};
			if (argv[0] === "gh") return { code: 0, stdout: btoa(repoList), stderr: "", timed_out: false };
		}
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("#lib/stores/crew.svelte.ts");

// A failed read of a crew server schedules its own retry on the shared store: it must not outlive this file.
afterEach(() => crew.dispose());
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { RecruitFlow } = await import("./recruit.svelte.ts");

const quick = { typingMs: 0, helloMs: 0 };
const { reaction } = await import("#lib/crew/crewSetup.ts");
const ide = [{ name: "atlas", path: "/Users/me/atlas", branch: "main" }];
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);
let opened: unknown[];
let debug: ReturnType<typeof spyOn>;

beforeEach(() => {
	calls = [];
	hostFails = {};
	folders = { "/srv/work/atlas": "dir", "/srv/readme": "file" };
	ready = ["omp"];
	offline = new Set();
	readable = new Set();
	repoList = "";
	checkGate = null;
	turn = null;
	opened = [];
	crew.servers = [
		{ key: HOST, name: "box", ok: true, crewmates: [{ id: "c0", name: "Zoro", agent: "omp" }] },
	];
	spyOn(crewNav, "openChat").mockImplementation(async (...a) => void opened.push(a));
	debug = spyOn(console, "debug").mockImplementation(() => {});
});
// `crewNav` is a singleton every later file of a run shares: its stubbed `openChat` goes back when each test ends.
afterEach(() => {
	mock.restore();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});

/** Answers the last question the conversation asks before the offer: the look (the first of the four). */
async function toOffer(flow) {
	expect(flow.question.step).toBe("look");
	await flow.answer({ option: "look:0" });
	expect(flow.question.step).toBe("offer");
}

async function started(seed = { hostKey: HOST }, projects = ide) {
	const flow = new RecruitFlow(seed, projects, quick);
	await flow.init();
	return flow;
}

test("starting the conversation creates nothing on the server, and the crewmate speaks first, as itself", async () => {
	const flow = await started();
	expect(flow.question.step).toBe("role");
	expect(flow.question.text, "the greeting is the job question").toBe(
		"Hi! I'm joining your crew. What am I going to do?",
	);
	expect(flow.messages, "no system line before the first question").toEqual([]);
	expect(sent("crewmate_create")).toEqual([]);
	expect(sent("crewmate_update")).toEqual([]);
});

test("picking a role dresses the face and stores the role in English, whatever the UI language", async () => {
	const flow = await started();
	const before = flow.draft.look;
	const hops = flow.react.n;
	await inLocale("pt-BR", () => flow.answer({ option: "review" }));
	expect(flow.draft.role).toBe("Review every PR");
	expect(flow.draft.look).toMatchObject({ tool: "magnifier", face: "round-glasses", color: before.color });
	expect(flow.react.n, "the face hops into its kit").toBe(hops + 1);
});

test("'Something else' waits for the person's own words and stores them as typed", async () => {
	const flow = await started();
	await flow.answer({ option: "other" });
	expect(flow.question.step, "the write-in option answers nothing by itself").toBe("role");
	expect(flow.focusInput).toBe(1);
	await flow.answer({ text: "  Triage the support inbox  " });
	expect(flow.draft.role).toBe("Triage the support inbox");
	expect(flow.draft.roleKey).toBe("other");
	expect(flow.question.step).toBe("project");
});

// Seen on a real crew server: a folder that does not exist read "… was not found. It may have been moved or deleted:
// refresh the file tree and try again", the file explorer's advice, in the recruit conversation.
test("a folder that is not on the crew server says so plainly, with no file-tree advice", async () => {
	const flow = await started();
	await flow.answer({ option: "ci" });
	hostFails.fs_stat = Object.assign(
		new Error(
			"/srv/nope was not found. It may have been moved or deleted: refresh the file tree and try again.",
		),
		{
			code: "fs.not_found",
			args: { path: "/srv/nope" },
		},
	);
	await flow.answer({ text: "/srv/nope" });
	expect(flow.question.step).toBe("project");
	expect(flow.inputError).toBe("There is no folder /srv/nope on the crew server.");
});

test("a project the crew server cannot open keeps the question, says why inline, and stays answerable", async () => {
	const flow = await started();
	await flow.answer({ option: "ci" });
	expect(flow.question.step).toBe("project");

	await flow.answer({ text: "/srv/nowhere" });
	expect(flow.question.step, "still asking").toBe("project");
	expect(flow.inputError).toContain("/srv/nowhere");
	expect(flow.draft.project).toBeNull();
	expect(flow.busy).toBe(false);

	await flow.answer({ text: "atlas" });
	expect(flow.inputError, "a relative path is explained, not toasted").not.toBe("");
	expect(flow.question.step).toBe("project");

	await flow.answer({ text: "/srv/readme" });
	expect(flow.inputError).toContain("/srv/readme");
	expect(flow.question.step).toBe("project");

	await flow.answer({ text: "/srv/work/atlas" });
	expect(flow.inputError).toBe("");
	expect(flow.draft.project).toMatchObject({ kind: "path", path: "/srv/work/atlas" });
	expect(flow.question.step).toBe("name");
	// The folder was looked up on the crew server, not on this Mac.
	expect(sent("fs_stat").every((c) => c.args.host === HOST)).toBe(true);
});

test("one of the person's projects goes as its git origin; one with no remote is refused inline", async () => {
	const flow = await started({ hostKey: HOST }, [...ide, { name: "scratch", path: "/Users/me/scratch" }]);
	await flow.answer({ option: "review" });
	await flow.answer({ option: "ide:scratch" });
	expect(flow.question.step).toBe("project");
	expect(flow.inputError).toContain("scratch");
	await flow.answer({ option: "ide:atlas" });
	expect(flow.draft.project).toMatchObject({ kind: "git", url: "https://github.com/me/atlas.git" });
});

// Crewmates of the old quiz were named "vc é o Juninho e vai cuidar…", and the guard that followed refused the sentence:
// "Você é o Carlos" got "that reads like instructions". The conversation reads it as a person would.
test("a name said in a sentence is understood: the name is taken, the job it gives too, and the crewmate says so", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "Você é o Carlos" });
	expect(flow.inputError).toBe("");
	expect(flow.draft.name).toBe("Carlos");
	expect(flow.question.step).not.toBe("name");
	expect(flow.messages.some((x) => x.kind === "crewmate" && x.text.includes("Carlos"))).toBe(true);

	const again = await started({ hostKey: HOST, project: ide[0] });
	await again.answer({ option: "review" });
	await again.answer({ text: "vc é o Juninho e vai cuidar do projeto" });
	expect(again.draft.name).toBe("Juninho");
	expect(again.draft.role).toBe("Cuidar do projeto");
});

test("a sentence with no name in it keeps the question and says how to answer; a few words are a name", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "cuida do projeto todo dia e revisa tudo" });
	expect(flow.question.step).toBe("name");
	expect(flow.draft.name).toBe("");
	expect(flow.inputError).not.toBe("");
	await flow.answer({ text: "mary jane watson" });
	expect(flow.draft.name).toBe("Mary Jane Watson");
});

// Answering the first question with everything at once ("you're Ada and will review every PR") should not be asked
// again piece by piece.
test("a first answer that names the crewmate skips the name question", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "other" });
	await flow.answer({ text: "você é o Carlos e vai revisar os PRs" });
	expect(flow.draft.role).toBe("Revisar os PRs");
	expect(flow.draft.name).toBe("Carlos");
	expect(flow.question.step).not.toBe("name");
});

test("Other names swaps the suggested names for new ones, never a taken one, and comes back round", async () => {
	crew.servers = [{ key: HOST, name: "box", ok: true, crewmates: [{ id: "z", name: "Zoro" }] }];
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	const first = flow.question.chips;
	expect(first).toHaveLength(3);
	flow.moreNames();
	const second = flow.question.chips;
	expect(second).toHaveLength(3);
	expect(second.some((n) => first.includes(n))).toBe(false);
	const seen = new Set([...first, ...second]);
	for (let i = 0; i < 30; i++) {
		flow.moreNames();
		expect(flow.question.chips).toHaveLength(3);
		expect(flow.question.chips).not.toContain("Zoro");
		for (const n of flow.question.chips) seen.add(n);
	}
	expect(flow.question.step).toBe("name");
	expect(seen.size).toBeGreaterThan(6);
});

test("a project that came with the click is not asked again", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	expect(flow.draft.project).toMatchObject({ kind: "git", name: "atlas" });
	await flow.answer({ option: "review" });
	expect(flow.question.step, "straight to the name").toBe("name");
});

test("a name over 40 characters is not taken and the question stays", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "n".repeat(41) });
	expect(flow.question.step).toBe("name");
	expect(flow.inputError).not.toBe("");
	expect(flow.question.chips).not.toContain("atlas");
	await flow.answer({ text: "Franky" });
	expect(flow.draft.name).toBe("Franky");
	await toOffer(flow);
});

test("Cancel creates nothing, however far the conversation went", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "Nami" });
	await toOffer(flow);
	flow.dispose();
	expect(sent("crewmate_create")).toEqual([]);
	expect(sent("crewmate_update")).toEqual([]);
	expect(opened).toEqual([]);
});

test("Recruit makes the one crewmate_create with every field and opens its chat", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await inLocale("pt-BR", () => flow.answer({ option: "ci" }));
	await flow.answer({ text: "Chopper" });
	await toOffer(flow);
	await flow.accept();

	const created = sent("crewmate_create");
	expect(created).toHaveLength(1);
	expect(created[0].args).toMatchObject({
		host: HOST,
		name: "Chopper",
		role: "Fix failing CI",
		agent: "omp",
		// Headless: its reply and its steps stream into the chat (`crew_text`, run events), and its usage is counted.
		engine: { kind: "omp" },
		approval: "ask",
		project: { kind: "git", url: "https://github.com/me/atlas.git" },
		look: { tool: "wrench", outfit: "apron" },
	});
	expect(created[0].args, "the crewmate is made whole: no setup step").not.toHaveProperty("setup_step");
	expect(sent("crewmate_update")).toEqual([]);
	expect(opened).toEqual([[HOST, "new1"]]);
	expect(flow.error).toBe("");
});

test("an edit on the offer card is what is created", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "Nami" });
	await toOffer(flow);
	expect(flow.setName("x".repeat(41))).toBe(false);
	expect(flow.setName("Robin")).toBe(true);
	expect(flow.setRole("Review PRs, kindly")).toBe(true);
	flow.draft.mode = "edits";
	flow.setLook({ ...flow.draft.look, hat: "crown" });
	await flow.accept();
	expect(sent("crewmate_create")[0].args).toMatchObject({
		name: "Robin",
		role: "Review PRs, kindly",
		approval: "edits",
		look: { hat: "crown" },
	});
});

test("a refused create keeps the offer, says why, and Recruit works again; a double click creates once", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "Nami" });
	await toOffer(flow);

	hostFails.crewmate_create = "provision: cannot make the Linux user";
	await flow.accept();
	expect(flow.error).toContain("cannot make the Linux user");
	expect(flow.question.step, "the offer stays").toBe("offer");
	expect(opened).toEqual([]);
	expect(flow.busy).toBe(false);

	delete hostFails.crewmate_create;
	await Promise.all([flow.accept(), flow.accept()]);
	expect(sent("crewmate_create")).toHaveLength(2);
	expect(flow.error).toBe("");
	expect(opened).toHaveLength(1);
});

// Regression (dogfood B7): the "Could not recruit" of a refused create stayed beside the offer after the person fixed the
// project, so it read as if the new project had been refused too.
test("a refusal of Recruit goes away as soon as any field of the offer changes", async () => {
	const edits = {
		project: (flow) => flow.setProject("https://github.com/me/other.git"),
		name: (flow) => flow.setName("Robin"),
		role: (flow) => flow.setRole("Review PRs"),
		mode: (flow) => flow.setMode("bypass"),
		engine: (flow) => flow.setEngine("omp"),
		look: (flow) => flow.setLook({ hat: "crown" }),
	};
	for (const [field, edit] of Object.entries(edits)) {
		readable.add("https://github.com/me/other.git");
		const flow = await started({ hostKey: HOST, project: ide[0] });
		await flow.answer({ option: "review" });
		await flow.answer({ text: "Nami" });
		await toOffer(flow);
		hostFails.crewmate_create = "provision: cannot make the Linux user";
		await flow.accept();
		expect(flow.error, `refused before editing ${field}`).toContain("cannot make the Linux user");
		await edit(flow);
		expect(flow.error, `${field} edited`).toBe("");
		delete hostFails.crewmate_create;
	}
});

// Dogfood B11: with no engine to speak, the crewmate's own canned lines are what the person reads; each must come from the
// app language's catalog, never from a literal or from English.
test("the canned conversation is all in the app's language: pt-BR lines are pt-BR catalog lines", async () => {
	const catalog = JSON.parse(
		readFileSync(join(import.meta.dir, "../../../../../../i18n/messages/crew_recruit/pt-BR.json"), "utf8"),
	);
	const lines = Object.entries(catalog)
		.filter(([k]) => k.startsWith("crew_recruit_react_") || k.startsWith("crew_recruit_ask_"))
		.map(
			([, v]) =>
				new RegExp(
					`^${String(v)
						.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
						.replace(/\\\{\w+\\\}/g, ".+")}$`,
				),
		);
	const flow = await inLocale("pt-BR", () => started({ hostKey: HOST, project: ide[0] }));
	await inLocale("pt-BR", () => flow.answer({ option: "review" }));
	await inLocale("pt-BR", () => flow.answer({ text: "Nami" }));
	const said = [...flow.messages.filter((x) => x.kind === "crewmate").map((x) => x.text), flow.question.text];
	expect(said.length).toBeGreaterThanOrEqual(3);
	for (const text of said) {
		expect(
			lines.some((re) => re.test(text)),
			`not a pt-BR catalog line: ${text}`,
		).toBe(true);
	}
});

// Seen on a real crew server: the engine checks took 3.7 s over SSH and the panel stood empty until the greeting.
test("the crewmate is typing from the first frame while the server is read, never an empty panel", async () => {
	const { promise, resolve } = Promise.withResolvers<void>();
	checkGate = promise;
	const flow = new RecruitFlow({ hostKey: HOST }, ide, quick);
	const init = flow.init();
	await Promise.resolve();
	expect(flow.typing, "typing while the engines are checked").toBe(true);
	expect(flow.messages).toEqual([]);
	resolve();
	await init;
	expect(flow.typing).toBe(false);
	expect(flow.question.step).toBe("role");
});

test("a server with no engine ready sends the person to the onboarding instead of asking", async () => {
	ready = [];
	const flow = await started();
	expect(flow.noEngine).toBe(true);
	expect(flow.typing, "no typing left over a server with nothing to say").toBe(false);
	expect(flow.question).toBeNull();
	expect(sent("crewmate_create")).toEqual([]);
});

// The engine and the mode used to be two questions of a quiz. They start on what the server usually runs and stay
// editable on the offer card.
test("the engine and the mode are never asked: the offer starts on the server's defaults and both stay editable", async () => {
	ready = ["omp", "claude"];
	const flow = await started({ hostKey: HOST, project: ide[0] });
	const asked = [flow.question.step];
	await flow.answer({ option: "review" });
	asked.push(flow.question.step);
	await flow.answer({ text: "Nami" });
	asked.push(flow.question.step);
	await toOffer(flow);
	expect(asked).toEqual(["role", "name", "look"]);
	expect(flow.draft).toMatchObject({ agent: "omp", mode: "ask" });
	expect(flow.engines.map((e) => e.id)).toEqual(["omp", "claude"]);

	flow.setEngine("claude");
	flow.draft.mode = "edits";
	await flow.accept();
	expect(sent("crewmate_create")[0].args).toMatchObject({ agent: "claude", approval: "edits" });
});

test("a crewmate an older client left at a setup step is finished with an update that clears the step", async () => {
	const half = {
		id: "old1",
		name: "New crewmate",
		role: "",
		agent: "omp",
		approval: "ask",
		mode: "ask",
		setup_step: "role",
		look: { color: "#3d5bff", eyes: "round", hat: "straw", tool: "none", outfit: "none", face: "none" },
	};
	const flow = RecruitFlow.finishing(half, HOST, quick);
	expect(flow.question).toBeNull();
	expect(flow.step).toBe("offer");
	expect(flow.setName("Nami")).toBe(true);
	expect(flow.setRole("Review every PR")).toBe(true);
	await flow.accept();
	expect(sent("crewmate_create")).toEqual([]);
	const [update] = sent("crewmate_update");
	expect(update.args).toMatchObject({
		host: HOST,
		id: "old1",
		name: "Nami",
		role: "Review every PR",
		setup_step: null,
	});
	expect(update.args, "the project it already has is left alone").not.toHaveProperty("project");
});

// Live check: Nami, left at the project step by the old flow with /srv/demo-app linked, opened an offer whose project
// read empty: the card copied `project.name`, which hostd does not send.
test("finishing a crewmate whose project hostd lists without a name shows the folder it points at", () => {
	const half = {
		id: "old2",
		name: "Nami",
		role: "Fix failing CI",
		agent: "claude",
		approval: "ask",
		mode: "ask",
		setup_step: "project",
		project: { kind: "path", path: "/srv/demo-app" },
		look: { color: "#3d5bff", eyes: "round", hat: "straw", tool: "none", outfit: "none", face: "none" },
	};
	const flow = RecruitFlow.finishing(half, HOST, quick);
	expect(flow.draft.project).toEqual({
		kind: "path",
		name: "demo-app",
		path: "/srv/demo-app",
		branch: undefined,
	});
});

// Two crewmates called Zoro cannot be told apart in the sidebar, mentions or notifications.
test("a name another crewmate of the server has is refused, whatever its case, in the question and on the offer", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	expect(flow.question.chips).not.toContain("Zoro");
	await flow.answer({ text: " zoro " });
	expect(flow.question.step).toBe("name");
	expect(flow.inputError, "the name as it would be written").toContain("Zoro");
	expect(flow.draft.name).toBe("");
	await flow.answer({ text: "Nami" });
	await toOffer(flow);
	expect(flow.nameProblem("ZORO")).toContain("already on your crew");
	expect(flow.setName("ZORO")).toBe(false);
	expect(flow.draft.name).toBe("Nami");
	// Keeping its own name is no clash when a half-set-up crewmate is finished.
	const mine = {
		id: "c0",
		name: "Zoro",
		role: "",
		agent: "omp",
		approval: "ask",
		mode: "ask",
		setup_step: "role",
		look: {},
	};
	expect(RecruitFlow.finishing(mine, HOST, quick).setName("zoro")).toBe(true);
});

// The VPN is off or the server is rebooting: that is not "no engine is set up", and must not open the first-run
// onboarding (which can lead to installing a duplicate server).
test("a server that cannot be reached says so with a retry; it is not sent to the onboarding", async () => {
	offline = new Set([HOST]);
	const flow = await started();
	expect(flow.noEngine).toBe(false);
	expect(flow.unreachable).toContain("Operation timed out");
	expect(flow.typing).toBe(false);
	expect(flow.question).toBeNull();

	offline = new Set();
	await flow.retry();
	expect(flow.unreachable).toBe("");
	expect(flow.question.step).toBe("role");
});

test("a server the app already knows is offline is not asked over SSH", async () => {
	crew.servers = [{ key: HOST, name: "box", ok: false, crewmates: [] }];
	const flow = await started();
	expect(flow.unreachable).not.toBe("");
	expect(calls.filter((c) => c.cmd === "crew_agent_check")).toEqual([]);
});

// The screenshot of the bug: a server whose tunnel was still coming up got "Can't reach crewdev: … still connecting" and a
// dead Retry. Its engines are checked over SSH, which does not need the tunnel: it is read, never called offline.
test("a server that is still connecting is read anyway; only one that failed is called offline", async () => {
	crew.servers = [{ key: HOST, name: "box", ok: false, conn: "connecting", crewmates: [] }];
	const flow = await started();
	expect(flow.unreachable).toBe("");
	expect(flow.question.step).toBe("role");
});

test("opening the form for this computer changes nothing on it; hosting starts with the press on Create", async () => {
	// Not hosting yet: it cannot be asked which engines are signed in.
	offline = new Set([""]);
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: false }];
	const { agents } = await import("#lib/stores/agents.svelte.ts");
	const before = agents.list;
	agents.list = [{ id: "omp", label: "omp", installed: true }];
	const flow = await started({ project: ide[0] });
	expect(flow.hostKey).toBe("");
	expect(flow.noEngine).toBe(false);
	await flow.answer({ option: "ci" });
	await flow.answer({ text: "Chopper" });
	await toOffer(flow);
	expect(sent("crew_host_start")).toEqual([]);

	offline.clear();
	await flow.accept();
	expect(sent("crew_host_start")).toHaveLength(1);
	expect(sent("crewmate_create")).toHaveLength(1);
	agents.list = before;
});

// Real app, 2026-12-30: the form stayed on "Recruiting…" for 12 to 24 s. `opencode auth list` takes over 20 s on a new
// install, and creating a Claude crewmate waited for every engine's answer.
test("an engine that does not answer holds neither the form nor the creation on another one", async () => {
	silentEngine = "opencode";
	const { engineLimit } = await import("#lib/crew/readyEngines.ts");
	const limit = engineLimit.ms;
	engineLimit.ms = 40;
	try {
		crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
		const flow = await started({ project: ide[0] });
		expect(flow.engines.map((e) => e.id)).toEqual(["claude"]);
		await flow.answer({ option: "ci" });
		await flow.answer({ text: "Chopper" });
		await toOffer(flow);
		await flow.accept();
		expect(flow.error).toBe("");
		expect(sent("crewmate_create")).toHaveLength(1);
	} finally {
		engineLimit.ms = limit;
		silentEngine = "";
	}
});

async function offerHere() {
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
	const flow = await started({ project: ide[0] });
	await flow.answer({ option: "ci" });
	await flow.answer({ text: "Chopper" });
	await toOffer(flow);
	return flow;
}

// Real app, 2026-12-30: an engine that never answered was refused with "No coding agent is signed in".
test("an engine that did not answer is not called signed out, and one that did is named", async () => {
	const flow = await offerHere();
	claude = { kept: "unknown", now: "unknown" };
	try {
		await flow.accept();
		expect(flow.error).toContain("Claude Code did not say whether it is signed in");
		claude = { kept: "needs_signin", now: "needs_signin" };
		await flow.accept();
		expect(flow.error).toContain("Claude Code is not signed in on this computer");
		expect(sent("crewmate_create")).toEqual([]);
	} finally {
		claude = { kept: "signed_in", now: "signed_in" };
	}
});

// hostd answers from what it kept, so the person who signed in as the message says was refused again.
test("signing in to the engine, or opening it, is enough for the next press on Recruit", async () => {
	for (const kept of ["needs_signin", "unknown"]) {
		calls.length = 0;
		const flow = await offerHere();
		claude = { kept, now: kept };
		await flow.accept();
		expect(flow.error).not.toBe("");
		claude.now = "signed_in";
		await flow.accept();
		expect(flow.error, kept).toBe("");
		expect(sent("crewmate_create"), kept).toHaveLength(1);
	}
});

test("a git URL is read on the crew server: an unreadable one is refused inline, with Connect GitHub for GitHub", async () => {
	const flow = await started();
	await flow.answer({ option: "ci" });
	await flow.answer({ text: "https://github.com/acme/private" });
	expect(flow.question.step).toBe("project");
	expect(flow.inputError).toContain("https://github.com/acme/private");
	expect(flow.inputError).toContain("could not read Username");
	expect(flow.needsGithub).toBe(true);
	expect(flow.draft.project).toBeNull();
	const ls = sent("exec").find((c) => c.args.argv[0] === "git");
	expect(ls.args.host, "asked where the crewmate will clone it").toBe(HOST);
	expect(ls.args.env).toMatchObject({ GIT_TERMINAL_PROMPT: "0" });

	readable.add("https://github.com/acme/private");
	await flow.answer({ text: "https://github.com/acme/private" });
	expect(flow.inputError).toBe("");
	expect(flow.needsGithub).toBe(false);
	expect(flow.draft.project).toMatchObject({ kind: "git", url: "https://github.com/acme/private" });
});

test("the project question lists every open project and the repositories of the server's GitHub login", async () => {
	repoList = "acme/api\nacme/web\n";
	const many = Array.from({ length: 6 }, (_, i) => ({ name: `proj${i}`, path: `/Users/me/proj${i}` }));
	const flow = await started({ hostKey: HOST }, many);
	await flow.answer({ option: "review" });
	await Promise.resolve();
	await new Promise((r) => setTimeout(r, 0));
	const ids = flow.question.options.map((o) => o.id);
	expect(ids.filter((id) => id.startsWith("ide:"))).toHaveLength(6);
	expect(ids).toContain("repo:acme/api");
	expect(ids).toContain("repo:acme/web");
	await flow.answer({ option: "repo:acme/web" });
	expect(flow.draft.project).toMatchObject({ kind: "git", url: "https://github.com/acme/web" });
});

test("changing the server on the offer reads its engines, and keeps the offer when it cannot recruit", async () => {
	const OTHER = "ssh:atlas-crew@other";
	crew.servers = [
		{ key: HOST, name: "box", ok: true, crewmates: [{ id: "c0", name: "Zoro", agent: "omp" }] },
		{ key: OTHER, name: "other", ok: true, crewmates: [{ id: "c9", name: "Nami", agent: "omp" }] },
	];
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "Robin" });
	await toOffer(flow);

	offline = new Set([OTHER]);
	await flow.setServer(OTHER);
	expect(flow.hostKey).toBe(HOST);
	expect(flow.error).toContain("Operation timed out");

	offline = new Set();
	await flow.setServer(OTHER);
	expect(flow.hostKey).toBe(OTHER);
	await flow.accept();
	expect(sent("crewmate_create")[0].args.host).toBe(OTHER);

	// Nami is already on `other`: a name the new server has is cleared and said.
	const again = await started({ hostKey: HOST, project: ide[0] });
	await again.answer({ option: "review" });
	await again.answer({ text: "Nami" });
	await toOffer(again);
	await again.setServer(OTHER);
	expect(again.draft.name).toBe("");
	expect(again.notice).toContain("Nami");
});

// ─── the crewmate's own words ─────────────────────────────────────────────────

const CAP_SERVER = () => [
	{
		key: HOST,
		name: "box",
		ok: true,
		recruitTurnCap: true,
		crewmates: [{ id: "c0", name: "Zoro", agent: "omp" }],
	},
];
const ROLE_LINES = [
	"Got it. That's a job I can do.",
	"Understood. I'll take that.",
	"Sounds like work for me.",
];
const NAME_QUESTION = "And what do you want to call me?";

/** A recruit on a server that can speak for the crewmate, answered up to the job; the project came with the click. */
async function speaking(reply, timing = quick) {
	crew.servers = CAP_SERVER();
	turn = reply;
	const flow = new RecruitFlow({ hostKey: HOST, project: ide[0] }, ide, timing);
	await flow.init();
	await flow.answer({ option: "review" });
	return flow;
}

test("with the server's engine the crewmate's own words are a message, the step keeps its question, and the request carries the whole conversation", async () => {
	crew.servers = CAP_SERVER();
	turn = () => ({ say: "Reviewing PRs, nice. What should I call myself?", engine: "omp", model: "m" });
	const flow = new RecruitFlow({ hostKey: HOST, project: ide[0] }, ide, quick);
	await flow.init();
	await inLocale("pt-BR", () => flow.answer({ option: "review" }));

	expect(flow.question.step).toBe("name");
	expect(flow.question.text, "the step keeps its question, in the app's language").toBe(
		"E como você quer me chamar?",
	);
	expect(flow.messages.at(-1)).toEqual({
		kind: "crewmate",
		text: "Reviewing PRs, nice. What should I call myself?",
	});
	expect(flow.question.chips, "the chips of the step still show under it").toHaveLength(3);
	expect(flow.messages, "no canned reaction next to the engine's words").toHaveLength(3);

	const [req] = sent("crew_recruit_turn");
	expect(req.args).toMatchObject({ host: HOST, agent: "omp", locale: "pt-BR", asking: "name" });
	expect(req.args.draft, "what is settled, and nothing else").toEqual({
		role: "Review every PR",
		project: "me/atlas",
	});
	expect(req.args.history.map((l) => l.from)).toEqual(["crewmate", "person"]);
	expect(req.args.history[0].text).toContain("crew");
	expect(req.args.history[1].text, "the bubble the person sees").toBe("Review every PR");
	expect(req.args, "the vibe is gone from the contract").not.toHaveProperty("vibe");

	// The next turn sees the engine's own bubble in the history.
	turn = () => ({ say: "Nami it is. Pick a look.", engine: "omp", model: "m" });
	await flow.answer({ text: "Nami" });
	const [, second] = sent("crew_recruit_turn");
	expect(second.args.asking).toBe("look");
	expect(second.args.draft).toMatchObject({ name: "Nami" });
	expect(second.args.history.map((l) => l.text)).toContain("Reviewing PRs, nice. What should I call myself?");
	expect(second.args.history.at(-1)).toEqual({ from: "person", text: "Nami" });
	// The engine is told the look is picked on the screen and never to ask for it: its words are its reaction, and the
	// screen's own question stays (in the live app the look step showed with no question at all).
	expect(flow.question.step).toBe("look");
	expect(flow.messages.at(-1)).toEqual({ kind: "crewmate", text: "Nami it is. Pick a look." });
	expect(flow.question.text).toBe("How about I look like this? Pick a look.");
});

test("a name the engine gives fills an empty name after the same checks as a typed one", async () => {
	const flow = await speaking(() => ({
		say: "Call me Carlos.",
		name: "  Carlos ",
		engine: "omp",
		model: "m",
	}));
	expect(flow.draft.name).toBe("Carlos");
	expect(flow.question.step, "the name is settled: straight to the look").toBe("look");
	expect(flow.messages.at(-1).text).toBe("Call me Carlos.");
	expect(flow.question.text).toBe("How about I look like this? Pick a look.");
});

test("a name the engine gives that is taken or over 40 characters is ignored, and the name is still asked", async () => {
	for (const name of ["zoro", "n".repeat(41)]) {
		const flow = await speaking(() => ({ say: "What is my name?", name, engine: "omp", model: "m" }));
		expect(flow.draft.name, name).toBe("");
		expect(flow.question.step, name).toBe("name");
		expect(flow.question.text).toBe(NAME_QUESTION);
		expect(flow.messages.at(-1).text).toBe("What is my name?");
	}
});

test("a job the engine gives never overwrites the one the person picked", async () => {
	const flow = await speaking(() => ({ say: "Okay.", role: "Bake bread", engine: "omp", model: "m" }));
	expect(flow.draft.role).toBe("Review every PR");
	expect(flow.draft.roleKey).toBe("review");
});

test("an engine that fails says nothing to the person: a canned reaction and the canned question, and the flow goes on", async () => {
	const flow = await speaking(() => {
		throw Object.assign(new Error("omp could not answer: it timed out"), {
			code: "crew.recruit.engine_failed",
			args: { engine: "omp", why: "it timed out" },
		});
	});
	expect(sent("crew_recruit_turn")).toHaveLength(1);
	expect(ROLE_LINES).toContain(flow.messages.at(-1).text);
	expect(flow.messages.at(-1).kind).toBe("crewmate");
	expect(flow.question.text).toBe(NAME_QUESTION);
	expect(flow.error + flow.inputError).toBe("");
	expect(flow.typing).toBe(false);
	expect(debug, "logged for the developer, not shown").toHaveBeenCalledTimes(1);

	await flow.answer({ text: "Nami" });
	expect(flow.draft.name).toBe("Nami");
	expect(flow.question.step).toBe("look");
});

// Which engines can speak is the server's to say (the list of engines lives in one registry, never in the app): the
// first refusal is the answer for the rest of this recruit, and the person never waits on a second one.
test("an engine the server refuses to speak through is asked once, and the canned words carry on", async () => {
	ready = ["codex"];
	crew.servers = CAP_SERVER();
	turn = () => {
		throw Object.assign(new Error("not this engine"), {
			code: "crew.recruit.unsupported_engine",
			args: { engine: "codex" },
		});
	};
	const flow = new RecruitFlow({ hostKey: HOST, project: ide[0] }, ide, quick);
	await flow.init();
	expect(flow.draft.agent).toBe("codex");
	await flow.answer({ option: "review" });
	expect(sent("crew_recruit_turn")).toHaveLength(1);
	expect(ROLE_LINES).toContain(flow.messages.at(-1).text);
	expect(flow.question.text).toBe(NAME_QUESTION);
	await flow.answer({ text: "Nami" });
	expect(sent("crew_recruit_turn"), "not asked again for the same engine").toHaveLength(1);
	expect(flow.question.step).toBe("look");
});

test("a server without the capability is never asked, and the person gets the canned reaction and question", async () => {
	turn = () => ({ say: "never", engine: "omp", model: "m" });
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	expect(sent("crew_recruit_turn")).toEqual([]);
	expect(ROLE_LINES).toContain(flow.messages.at(-1).text);
	expect(flow.question.text).toBe(NAME_QUESTION);
});

test("a reply after the wait is over changes nothing: the canned words are already on screen", async () => {
	const { promise: gate, resolve } = Promise.withResolvers<void>();
	const flow = new RecruitFlow({ hostKey: HOST, project: ide[0] }, ide, { ...quick, turnMs: 30 });
	crew.servers = CAP_SERVER();
	turn = async () => {
		await gate;
		return { say: "Sorry I am late.", name: "Zoe", engine: "omp", model: "m" };
	};
	await flow.init();
	const answering = flow.answer({ option: "review" });
	await until(() => sent("crew_recruit_turn").length === 1);
	expect(flow.typing, "the face works while it waits").toBe(true);
	expect(flow.question, "and nothing is asked yet").toBeNull();
	await answering;

	expect(ROLE_LINES).toContain(flow.messages.at(-1).text);
	expect(flow.question.text).toBe(NAME_QUESTION);
	const shown = flow.messages.length;

	resolve();
	await new Promise((r) => setTimeout(r, 10));
	expect(flow.draft.name, "the late name is not taken").toBe("");
	expect(flow.question.text).toBe(NAME_QUESTION);
	expect(flow.messages).toHaveLength(shown);
	expect(flow.question.step).toBe("name");
});

test("the canned reaction is one of several lines, the same for the same recruit", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	const said = flow.messages.at(-1).text;
	expect(said).toBe(reaction("role", `${flow.faceSeed}:${flow.messages.length - 1}`));
	await flow.answer({ text: "Carlos" });
	expect(flow.messages.at(-1).text).toContain("Carlos");
});

// ─── asleep, the look step, birth ─────────────────────────────────────────────

test("the crewmate sleeps while the server is read, and wakes with a hop when an engine is ready", async () => {
	const { promise, resolve } = Promise.withResolvers<void>();
	checkGate = promise;
	const flow = new RecruitFlow({ hostKey: HOST }, ide, quick);
	const hops = flow.react.n;
	const init = flow.init();
	await Promise.resolve();
	expect(flow.waking).toBe(true);
	resolve();
	await init;
	expect(flow.waking).toBe(false);
	expect(flow.react.n).toBe(hops + 1);
	expect(flow.question.step).toBe("role");
});

test("a server that cannot be reached leaves the crewmate awake, saying why", async () => {
	offline = new Set([HOST]);
	const flow = await started();
	expect(flow.waking).toBe(false);
});

async function atLook(name = "Nami") {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "ci" });
	await flow.answer({ text: name });
	expect(flow.question.step).toBe("look");
	return flow;
}

test("the look step deals four looks to try on: trying one on commits nothing, picking one commits it, Shuffle deals four new ones", async () => {
	const flow = await atLook();
	const q = flow.question;
	expect(q.looks).toHaveLength(4);
	expect(q.options).toHaveLength(4);
	expect(q.input, "no text box on this step").toBeUndefined();
	expect(new Set(q.looks.map((l) => l.color)).size).toBe(4);
	for (const l of q.looks) expect(l).toMatchObject({ tool: "wrench", outfit: "apron" });

	const mine = { ...flow.draft.look };
	flow.tryLook(2);
	expect(flow.faceLook, "the big face wears it").toEqual(q.looks[2]);
	expect(flow.draft.look, "but it is not the crewmate's yet").toEqual(mine);
	flow.tryLook(null);
	expect(flow.faceLook).toEqual(mine);

	const first = flow.question.looks.map((l) => ({ ...l }));
	flow.shuffleLooks();
	expect(flow.question.step).toBe("look");
	flow.question.looks.forEach((l, i) => expect(l.color).not.toBe(first[i].color));
	expect(flow.draft.look, "dealing again picks nothing").toEqual(mine);

	const pick = { ...flow.question.looks[1] };
	const hops = flow.react.n;
	await flow.answer({ option: "look:1" });
	expect(flow.draft.look).toEqual(pick);
	expect(flow.react.n, "the face hops").toBe(hops + 1);
	expect(flow.preview).toBeNull();
	expect(flow.question.step).toBe("offer");
	await flow.accept();
	expect(sent("crewmate_create")[0].args.look).toMatchObject(pick);
});

test("the same recruit is dealt the same four looks again, a different recruit others", async () => {
	const a = await atLook();
	const b = await atLook();
	expect(a.faceSeed).not.toBe(b.faceSeed);
	expect(a.question.looks.map((l) => l.color)).not.toEqual(b.question.looks.map((l) => l.color));
});

test("words typed at the look step are understood and fill what is empty, while the look is still to pick", async () => {
	const flow = await started({ hostKey: HOST });
	await flow.answer({ option: "ci" });
	await flow.answer({ option: "none" });
	await flow.answer({ text: "Nami" });
	expect(flow.question.step).toBe("look");
	expect(flow.draft.project).toBeNull();

	await flow.answer({ text: "hmm, let me think" });
	expect(flow.question.step, "nothing understood: nothing happens").toBe("look");
	expect(flow.messages.at(-1).kind).toBe("crewmate");
	const before = flow.messages.length;

	await flow.answer({ text: "work on /srv/work/atlas" });
	expect(flow.draft.project).toMatchObject({ kind: "path", path: "/srv/work/atlas" });
	expect(flow.question.step, "the look is still to pick").toBe("look");
	expect(flow.question.looks).toHaveLength(4);
	expect(flow.messages.length).toBeGreaterThan(before);
});

test("Recruit cheers the face before the chat opens", async () => {
	const flow = await atLook();
	await flow.answer({ option: "look:0" });
	expect(flow.cheer).toBe(0);
	await flow.accept();
	expect(flow.cheer).toBe(1);
	expect(opened).toEqual([[HOST, "new1"]]);
});
