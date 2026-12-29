// The user-level omp hook (`atlas setup omp` installs crates/atlas-cli/src/commands/setup/atlas_hook.ts in every omp
// session). What the guard decides is atlas_work::guard's (testdata/agent-guard-cases.json); here: what the hook asks
// `atlas` and what it does with the answer. `atlas` is a stand-in on PATH.
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import atlasHook from "../crates/atlas-cli/src/commands/setup/atlas_hook.ts";

type Handler = (event: unknown, ctx: unknown) => Promise<{ block: true; reason: string } | { message: unknown } | undefined>;
function handlers(exec: () => Promise<{ code: number; stdout?: string }> = async () => ({ code: 0, stdout: "{}" })): Record<string, Handler> {
	const h: Record<string, Handler> = {};
	atlasHook({
		exec,
		on: (name: string, fn: Handler) => {
			h[name] = fn;
		},
	} as never);
	return h;
}
const toolCall = handlers().tool_call as Handler;

let tmp: string;
let asked: string;
let path: string | undefined;

beforeAll(() => {
	tmp = realpathSync(mkdtempSync(join(tmpdir(), "atlas-hook-")));
	asked = join(tmp, "asked.json");
	const bin = join(tmp, "bin");
	mkdirSync(bin);
	// Refuses a payload that says "forbidden", as `atlas hook omp guard` prints a refusal.
	writeFileSync(join(bin, "atlas"), `#!/bin/sh\ncat > '${asked}'\ngrep -q forbidden '${asked}' && echo '{"block":true,"reason":"refused: forbidden"}'\nexit 0\n`);
	chmodSync(join(bin, "atlas"), 0o755);
	path = process.env.PATH;
	process.env.PATH = `${bin}${delimiter}${path}`;
});
afterAll(() => {
	process.env.PATH = path;
	rmSync(tmp, { recursive: true, force: true });
});

const bash = (command: string) => ({ toolName: "bash", input: { command } });
const manager = { getSessionId: () => "sub-1", getHeader: () => ({ forkTrigger: "task" }) };

describe.skipIf(process.platform === "win32")("the agent guard", () => {
	test("a refusal blocks the call, and atlas is told the tool, the cwd and the session", async () => {
		expect(await toolCall(bash("forbidden"), { cwd: tmp, sessionManager: manager })).toEqual({ block: true, reason: "refused: forbidden" });
		expect(JSON.parse(readFileSync(asked, "utf8"))).toEqual({ toolName: "bash", input: { command: "forbidden" }, cwd: tmp, session_id: "sub-1", session_header: { forkTrigger: "task" } });
		expect(await toolCall(bash("ls"), { cwd: tmp })).toBeUndefined();
	});

	test("read tools and a cwd with its own guard extension start no process", async () => {
		rmSync(asked, { force: true });
		expect(await toolCall({ toolName: "read", input: { path: "forbidden" } }, { cwd: tmp })).toBeUndefined();
		const repo = join(tmp, "repo");
		mkdirSync(join(repo, ".omp", "extensions"), { recursive: true });
		writeFileSync(join(repo, ".omp", "extensions", "agent-guard.ts"), "export default function () {}\n");
		expect(await toolCall(bash("forbidden"), { cwd: repo })).toBeUndefined();
		expect(existsSync(asked)).toBe(false);
	});

	test("malformed events and contexts never throw", async () => {
		const cyc: Record<string, unknown> = { toolName: "bash" };
		cyc.input = { command: cyc };
		const events: unknown[] = [undefined, null, 5, "x", [], {}, { toolName: "bash" }, { toolName: "bash", input: null }, { toolName: "bash", input: { command: 5 } }, cyc];
		for (const e of events) {
			for (const ctx of [undefined, null, {}, { cwd: 5 }, { cwd: tmp, sessionManager: { getSessionId: () => { throw new Error("boom"); } } }]) await toolCall(e, ctx);
		}
	});
});

test("the atlas dev guard still works", async () => {
	const project = join(tmpdir(), `atlas-hook-dev-${process.pid}`);
	mkdirSync(project, { recursive: true });
	writeFileSync(join(project, "atlas.yaml"), "name: p\n");
	try {
		expect(await toolCall(bash("atlas dev"), { cwd: project })).toMatchObject({ block: true, reason: expect.stringContaining("interactive TUI") });
		expect(await toolCall(bash("atlas dev --status"), { cwd: project })).toBeUndefined();
	} finally {
		rmSync(project, { recursive: true, force: true });
	}
});

// #1460: what atlas.yaml declares heavy is answered by `atlas heavy check`.
test("a heavy command of an Atlas project is refused with the queued form atlas gives, and only then", async () => {
	const project = mkdtempSync(join(tmpdir(), "atlas-hook-heavy-"));
	writeFileSync(join(project, "atlas.yaml"), "name: demo\n");
	const call = bash("bun run check");
	const queued = "atlas run --heavy --label check -- bun run check";
	const refuses = handlers(async () => ({ code: 1, stdout: JSON.stringify({ queued, refusal: `refused:\n  ${queued}` }) })).tool_call as Handler;
	expect(await refuses(call, { cwd: project })).toMatchObject({ block: true, reason: expect.stringContaining(queued) });
	const passes = handlers(async () => ({ code: 0, stdout: '{"queued":null}' })).tool_call as Handler;
	expect(await passes(call, { cwd: project })).toBeUndefined();
	rmSync(project, { recursive: true, force: true });
});
