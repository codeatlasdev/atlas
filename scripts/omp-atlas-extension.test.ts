// The omp extension `atlas setup omp` installs, loaded as omp loads it, against an `atlas` that records its calls.
import { afterAll, beforeAll, expect, test } from "bun:test";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";

const dir = mkdtempSync(join(tmpdir(), "omp-atlas-"));
const calls = join(dir, "calls");
const saved = { ...process.env };

type Handler = (event: Record<string, unknown>, ctx: Record<string, unknown>) => unknown;
const handlers = new Map<string, Handler[]>();
type Execute = (id: string, p: Record<string, unknown>, signal: AbortSignal | undefined) => Promise<unknown>;
const tools = new Map<string, { execute: Execute }>();
const schema: Record<string, () => unknown> = {};
for (const kind of ["string", "number", "boolean", "array", "object", "optional", "describe"]) schema[kind] = () => schema;

beforeAll(async () => {
	// `pid:1` is an agent Atlas knows, `pid:2` is not, `pid:3` may do more, and for `pid:4` hostd is down.
	writeFileSync(
		join(dir, "atlas"),
		`#!/bin/sh
echo "$*" >> "${calls}"
case "$*" in
  *pid:1*) echo '{"ok":true,"to":"shop/omp","id":"ab12cd34"}' ;;
  *pid:2*) echo '{"ok":false,"code":"mail.refused","reason":"unknown_name"}'; exit 1 ;;
  *pid:3*) echo '{"ok":false,"code":"mail.refused","reason":"more_power"}'; exit 1 ;;
  *pid:4*) echo '{"ok":false,"code":"mail.hostd_down"}'; exit 1 ;;
  *intro*) echo '{"ok":true,"text":"You are the agent \\"shop/claude\\" in Atlas."}' ;;
  *) echo '{"ok":true}' ;;
esac
`,
	);
	chmodSync(join(dir, "atlas"), 0o755);
	process.env.PATH = `${dir}${delimiter}${process.env.PATH}`;
	// A project chat: no hook endpoint, only the chat's id.
	delete process.env.ATLAS_HOOK_ENDPOINT;
	delete process.env.ATLAS_PANE_KEY;
	delete process.env.ATLAS_PTY_ID;
	process.env.ATLAS_CHAT_ID = "c1";
	// Imported here: the extension reads the environment when it loads.
	const { default: extension } = await import("../crates/atlas-cli/src/commands/setup/atlas_status.ts");
	extension({
		on: (name: string, h: Handler) => void handlers.set(name, [...(handlers.get(name) ?? []), h]),
		registerTool: (tool) => void tools.set(tool.name, tool),
		zod: schema as never,
	});
});

afterAll(() => {
	process.env = saved;
	rmSync(dir, { recursive: true, force: true });
});

const write = (path: string, content = "hi") => handlers.get("tool_call")![0]!({ toolName: "write", input: { path, content } }, {});

test.skipIf(process.platform === "win32")("a session in an Atlas chat gets the tools and is told who it is, once", async () => {
	expect([...tools.keys()].sort()).toEqual(
		["atlas_agent_ask", "atlas_agent_inbox", "atlas_agent_reply", "atlas_agent_send", "atlas_agent_start", "atlas_agent_wait", "atlas_agents"],
	);
	const ctx = { sessionManager: { getSessionId: () => "s1" } };
	const start = () => Promise.all(handlers.get("before_agent_start")!.map((h) => h({}, ctx)));
	expect(JSON.stringify(await start())).toContain("shop/claude");
	expect(JSON.stringify(await start())).not.toContain("shop/claude");
	await tools.get("atlas_agent_send")!.execute("1", { to: "shop/omp", text: "--hi" }, undefined);
	expect(readFileSync(calls, "utf8")).toContain("agent --json send -- shop/omp --hi");
});

test.skipIf(process.platform === "win32")("omp's own write to another session goes through Atlas, and only what Atlas knows", async () => {
	expect(await write("agent://1")).toMatchObject({ block: true, reason: expect.stringContaining('"shop/omp"') });
	expect(await write("agent://2")).toBeUndefined();
	expect(await write("agent://3")).toMatchObject({ block: true, reason: expect.stringContaining("more_power") });
	// Nothing but "no such agent" lets omp deliver it itself.
	expect(await write("agent://4")).toMatchObject({ block: true, reason: expect.stringContaining("hostd_down") });
	expect(await write("agent://3?x=1")).toMatchObject({ block: true });
	expect(await write("agent://2", "x".repeat(8193))).toMatchObject({ block: true, reason: expect.stringContaining("8 KB") });
	expect(await write("agent://2", "a\0b")).toMatchObject({ block: true });
	// Its own subagents are omp's.
	expect(await write("agent://Reviewer")).toBeUndefined();
	expect(readFileSync(calls, "utf8")).not.toContain("Reviewer");
});
