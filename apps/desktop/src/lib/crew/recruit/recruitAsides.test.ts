// @ts-nocheck bun test runtime types are not part of the app tsconfig
/** What is typed into the recruit chat and is no answer: a job where a name was expected, a "you choose", a question. */
import "../../../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { tauriMock } from "../../../../test/tauri.ts";

const HOST = "ssh:atlas-crew@box";
/** What `crew_recruit_turn` answers; null while a test has no engine to script. */
let turn: ((args: Record<string, unknown>) => unknown) | null = null;

tauriMock("@tauri-apps/api/core", () => ({
	invoke: async (name: string, a: Record<string, unknown> = {}) => {
		if (name === "crew_agent_check") return { installed: true, signed_in: true };
		if (name === "project_git_info") return { url: "https://github.com/me/atlas.git" };
		if (name !== "host_call") return null;
		return a.cmd === "crew_recruit_turn" ? turn?.(a.args) : null;
	},
}));
tauriMock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
await (await import("../../../../test/uiKit.ts")).installUiKit();

const { crew } = await import("#lib/stores/crew.svelte.ts");
const { RecruitFlow } = await import("./recruit.svelte.ts");

const ide = [{ name: "atlas", path: "/Users/me/atlas", branch: "main" }];

beforeEach(() => {
	turn = null;
	crew.servers = [{ key: HOST, name: "box", ok: true, crewmates: [] }];
});
afterEach(() => {
	crew.dispose();
	crew.servers = [{ key: "", name: "This computer", crewmates: [], ok: true }];
});

async function started(seed = { hostKey: HOST }) {
	const flow = new RecruitFlow(seed, ide, { typingMs: 0, helloMs: 0 });
	await flow.init();
	return flow;
}

// Regression (audit 1.5.0-alpha.32, L5-024): the job sentence named the crewmate, "tanto faz" was a name, and a
// question was saved as the job.
test("a job said as 'you are a ...' keeps the job and still asks the name", async () => {
	const flow = await started({ hostKey: HOST, project: ide[0] });
	await flow.answer({ text: "você é um revisor de código" });
	expect(flow.draft.role).toBe("você é um revisor de código");
	expect(flow.draft.name).toBe("");
	expect(flow.question.step).toBe("name");
});

test.each(["não sei", "tanto faz", "whatever", "you choose"])(
	"%p at the name question makes the crewmate pick a name and say which",
	async (text) => {
		const flow = await started({ hostKey: HOST, project: ide[0] });
		await flow.answer({ option: "review" });
		const offered = flow.question.chips;
		await flow.answer({ text });
		expect(offered).toContain(flow.draft.name);
		expect(flow.messages.at(-1).kind).toBe("crewmate");
		expect(flow.messages.at(-1).text).toContain(flow.draft.name);
		expect(flow.question.step).toBe("look");
	},
);

test("a question typed at any step is answered and asked again, never saved", async () => {
	const flow = await started();
	const stays = async (step) => {
		const text = "o que você sabe fazer?";
		const before = JSON.stringify(flow.draft);
		await flow.answer({ text });
		expect(flow.question.step).toBe(step);
		expect(JSON.stringify(flow.draft)).toBe(before);
		expect(flow.messages.at(-2)).toEqual({ kind: "user", text });
		expect(flow.messages.at(-1).kind).toBe("crewmate");
	};
	await stays("role");
	await flow.answer({ option: "review" });
	await stays("project");
	await flow.answer({ option: "none" });
	await stays("name");
	await flow.answer({ text: "Nami" });
	await stays("look");
});

test("an engine that can speak answers the question, and nothing it says about a name is taken", async () => {
	crew.servers[0].recruitTurnCap = true;
	turn = () => ({ say: "I read diffs.", name: "Diff", role: "Reads diffs" });
	const flow = await started();
	await flow.answer({ text: "what can you do?" });
	expect(flow.messages.at(-1)).toEqual({ kind: "crewmate", text: "I read diffs." });
	expect([flow.draft.name, flow.draft.role, flow.question.step]).toEqual(["", "", "role"]);
});

test("'não sei' as a job or a project is not saved", async () => {
	const flow = await started();
	await flow.answer({ text: "não sei" });
	expect([flow.draft.role, flow.question.step]).toEqual(["", "role"]);
	expect(flow.inputError).not.toBe("");
});
