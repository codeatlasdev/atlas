// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Recruiting against a scripted Tauri boundary: the conversation holds every answer, a project the crew server cannot
 * open keeps its question answerable, Cancel creates nothing, and Recruit makes the one `crewmate_create` with every
 * field. A crewmate left at a setup step is finished with an update that clears the step.
 */
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, mock, spyOn, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";
import { inLocale } from "../../../../test/locale.ts";

const HOST = "ssh:atlas-crew@box";
let calls: { cmd: string; args: Record<string, unknown> }[] = [];
let hostFails: Record<string, string> = {};
let folders: Record<string, "dir" | "file"> = {};
let ready: string[] = ["omp"];
/** Servers whose engine check cannot connect (offline, VPN off): the check rejects instead of answering. */
let offline: Set<string> = new Set();
/** The git URLs the crew server can read; `ls-remote` of any other fails like a private repository. */
let readable = new Set<string>();
let repoList = "";
/** While set, every engine check waits for it: the check of a real server takes seconds over SSH. */
let checkGate: Promise<void> | null = null;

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
	offline = new Set();
	readable = new Set();
	repoList = "";
	checkGate = null;
	opened = [];
	crew.servers = [
		{ key: HOST, name: "box", ok: true, crewmates: [{ id: "c0", name: "Zoro", agent: "omp" }] },
	];
	spyOn(crewNav, "openChat").mockImplementation(async (...a) => void opened.push(a));
});
// `crewNav` is a singleton every later file of a run shares: its stubbed `openChat` goes back when each test ends.
afterEach(() => {
	mock.restore();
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
	await flow.answer({ text: "não sei, escolhe um pra mim por favor" });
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

test("with no crew server at all the onboarding adds one", async () => {
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
	const flow = await started({});
	expect(flow.noEngine).toBe(true);
	expect(flow.unreachable).toBe("");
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
