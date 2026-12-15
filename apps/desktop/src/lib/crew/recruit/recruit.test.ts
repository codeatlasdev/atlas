// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Recruiting against a scripted Tauri boundary: the conversation holds every answer, a project the crew server cannot
 * open keeps its question answerable, Cancel creates nothing, and Recruit makes the one `crewmate_create` with every
 * field. A crewmate left at a setup step is finished with an update that clears the step.
 */
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { inLocale } from "../../../../test/locale.ts";

const HOST = "ssh:atlas-crew@box";
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let hostFails: Record<string, string> = {};
let folders: Record<string, "dir" | "file"> = {};
let ready: string[] = ["omp"];
/** While set, every engine check waits for it: the check of a real server takes seconds over SSH. */
let checkGate: Promise<void> | null = null;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name: string, a: Record<string, unknown> = {}) => {
		if (name === "crew_agent_check") {
			if (checkGate) await checkGate;
			return { installed: ready.includes(a.agentId), signed_in: ready.includes(a.agentId) };
		}
		if (name === "project_git_info")
			return { url: a.path === "/Users/me/atlas" ? "https://github.com/me/atlas.git" : null };
		if (name !== "host_call") return null;
		const { cmd, args } = a as { cmd: string; args: Record<string, unknown> };
		calls.push({ cmd, args });
		if (hostFails[cmd]) throw new Error(hostFails[cmd]);
		if (cmd === "fs_stat") {
			const kind = folders[args.path as string];
			if (!kind) throw new Error(`${args.path}: No such file or directory`);
			return { kind, size: 0, mtime: 0 };
		}
		if (cmd === "crewmate_create") return { id: "new1" };
		return null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("#lib/stores/crew.svelte.ts");
const { crewNav } = await import("#lib/crew/workspace/navigate.svelte.ts");
const { RecruitFlow } = await import("./recruit.svelte.ts");

const quick = { typingMs: 0, helloMs: 0 };
const ide = [{ name: "atlas", path: "/Users/me/atlas", branch: "main" }];
const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);
let opened: unknown[];

beforeEach(() => {
	calls = [];
	hostFails = {};
	folders = { "/srv/work/atlas": "dir", "/srv/readme": "file" };
	ready = ["omp"];
	checkGate = null;
	opened = [];
	crew.servers = [
		{ key: HOST, name: "box", ok: true, crewmates: [{ id: "c0", name: "Zoro", agent: "omp" }] },
	];
	spyOn(crewNav, "openChat").mockImplementation(async (...a) => void opened.push(a));
});
afterEach(() => {
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});

/** Answers the last question the conversation asks before the offer: the mode (its default). */
async function toOffer(flow) {
	expect(flow.question.step).toBe("mode");
	await flow.answer({ option: flow.draft.mode });
	expect(flow.question.step).toBe("offer");
}

async function started(seed = { hostKey: HOST }, projects = ide) {
	const flow = new RecruitFlow(seed, projects, quick);
	await flow.init();
	return flow;
}

test("starting the conversation creates nothing on the server", async () => {
	const flow = await started();
	expect(flow.question.step).toBe("role");
	expect(flow.messages[0].kind).toBe("crewmate");
	expect(sent("crewmate_create")).toEqual([]);
	expect(sent("crewmate_update")).toEqual([]);
});

test("picking a role dresses the face and stores the role in English, whatever the UI language", async () => {
	const flow = await started();
	const before = flow.draft.look;
	await inLocale("pt-BR", () => flow.answer({ option: "review" }));
	expect(flow.draft.role).toBe("Review every PR");
	expect(flow.draft.look).toMatchObject({ tool: "magnifier", face: "round-glasses", color: before.color });
	expect(flow.react.n).toBe(1);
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

// Crewmates of the old quiz were named "vc é o Juninho e vai cuidar…": the instructions went into the name. A sentence
// answer to the name question is refused with where it belongs; a name of a few words is taken.
test("instructions typed as the name are not taken as one; the question says where they go", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ option: "review" });
	await flow.answer({ text: "vc é o Juninho e vai cuidar do projeto" });
	expect(flow.question.step).toBe("name");
	expect(flow.draft.name).toBe("");
	expect(flow.inputError).toContain("job");
	await flow.answer({ text: "Juninho, o revisor" });
	expect(flow.question.step).toBe("name");
	await flow.answer({ text: "Mary Jane Watson" });
	expect(flow.draft.name).toBe("Mary Jane Watson");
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
	await flow.answer({ text: "Zoro" });
	expect(flow.draft.name).toBe("Zoro");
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

test("with several engines ready the conversation asks which, starting on the server's usual one", async () => {
	ready = ["omp", "claude"];
	const flow = await started({ hostKey: HOST, project: ide[0] });
	expect(flow.draft.agent).toBe("omp");
	await flow.answer({ option: "review" });
	await flow.answer({ text: "Nami" });
	expect(flow.question.step).toBe("engine");
	await flow.answer({ option: "claude" });
	expect(flow.question.step).toBe("mode");
	await flow.answer({ option: "edits" });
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
