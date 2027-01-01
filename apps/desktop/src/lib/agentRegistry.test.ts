// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Contract with Rust: `crates/atlas-core/data/agents.json` is the file `atlas_core::agents` embeds (its own test
 * proves the parsed Rust list serializes back to exactly this file), and the file this module imports. These
 * tests pin what the frontend reads off it.
 */
import { expect, test } from "bun:test";
import {
	BUILTIN_AGENTS,
	builtinAgent,
	canWriteCommits,
	isBuiltinAgent,
	resumeCommand,
	type BuiltinAgent,
} from "./agentRegistry.ts";

const KEYS: (keyof BuiltinAgent)[] = [
	"ask_args",
	"bin",
	"can_ask",
	"chat",
	"env_markers",
	"fork",
	"gate",
	"id",
	"install",
	"key_env",
	"label",
	"one_shot",
	"packages",
	"prompt_flag",
	"reports_at_start",
	"reports_usd",
	"resume",
	"sessions_dir",
	"setup",
	"stdin_tool",
	"suspend",
	"system_prompt",
	"takes_model",
	"yolo_args",
];

test("every entry has exactly the fields the BuiltinAgent type reads, with the right kinds", () => {
	for (const a of BUILTIN_AGENTS) {
		expect(Object.keys(a).sort()).toEqual(KEYS);
		for (const k of ["id", "label", "bin", "setup", "install", "key_env"]) expect(a[k]).toBeString();
		expect(a.resume.some((t) => t.includes("{session}"))).toBe(true);
		expect(typeof a.can_ask).toBe("boolean");
		expect(typeof a.chat).toBe("boolean");
		// Without one, nothing tells a person's shell from one this agent runs, and it could answer its own requests.
		expect(a.env_markers.length > 0 && a.env_markers.every((k) => /^[A-Z_]+$/.test(k))).toBe(true);
		expect(typeof a.suspend).toBe("boolean");
		expect(typeof a.reports_at_start).toBe("boolean");
		expect([null, "flag", "own"]).toContain(a.fork);
		expect([null, "every", "new_session"]).toContain(a.system_prompt);
		expect(typeof a.reports_usd).toBe("boolean");
		expect(typeof a.takes_model).toBe("boolean");
		expect(typeof a.stdin_tool).toBe("boolean");
		expect(Array.isArray(a.packages) && a.packages.every((p) => typeof p === "string")).toBe(true);
		// hostd decides the calls of an engine that cannot ask through a gate (R16): exactly those name one.
		expect(a.gate !== null).toBe(!a.can_ask);
		expect(a.one_shot === null || a.one_shot[0] === a.bin).toBe(true);
	}
	expect(new Set(BUILTIN_AGENTS.map((a) => a.id)).size).toBe(BUILTIN_AGENTS.length);
});

test("OpenCode is built in, with hooks, but is not offered for commit messages (no verified one-shot run)", () => {
	expect(builtinAgent("opencode")).toMatchObject({
		label: "OpenCode",
		setup: "opencode",
		prompt_flag: "--prompt",
	});
	expect(isBuiltinAgent("opencode")).toBe(true);
	expect(canWriteCommits("opencode")).toBe(false);
	expect(BUILTIN_AGENTS.filter((a) => canWriteCommits(a.id)).map((a) => a.id)).toEqual([
		"omp",
		"claude",
		"codex",
	]);
});

test("a custom or missing agent is not built in and cannot write commits", () => {
	for (const id of ["my-agent", "", undefined]) {
		expect(isBuiltinAgent(id)).toBe(false);
		expect(canWriteCommits(id)).toBe(false);
	}
});

test("the resume line follows each agent's own resume argv", () => {
	expect(resumeCommand("codex", "S1")).toBe("codex resume S1");
	expect(resumeCommand("claude", "S1")).toBe("claude --resume S1");
	expect(resumeCommand("omp", "/tmp/s.jsonl")).toBe("omp --resume /tmp/s.jsonl");
	expect(resumeCommand("opencode", "S1")).toBe("opencode --session S1");
	// A session of an agent the registry does not know keeps the old generic form.
	expect(resumeCommand("gemini", "S1")).toBe("gemini --resume S1");
});
