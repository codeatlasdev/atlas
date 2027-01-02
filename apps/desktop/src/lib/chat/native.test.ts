// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import * as fx from "./fixtures.ts";
import { viewTurn } from "./view.ts";
import { callText } from "./words.ts";
import { m } from "#lib/i18n/m.ts";

// Reported 2027-01-02: omp's calls to its agents and jobs read as files ("Read agent://peers?all").
test("omp's own agent, job and wait calls are said as what they do", () => {
	const said = (tool, summary) => callText({ tool, summary });
	expect(said("read", "agent://")).toBe(m.chat_native_agents());
	expect(said("read", "history://Reviewer")).toBe(m.chat_native_agent_read({ name: "Reviewer" }));
	expect(said("edit", "agent://36064")).toBe(m.chat_native_agent_wrote({ name: "36064" }));
	expect(said("write", "proc://bg_1/kill")).toBe(m.chat_native_job_stopped({ name: "bg_1" }));
	expect(said("wait", undefined)).toBe(m.chat_native_waited());
	expect(said("read", "src/agent.ts")).toBe(m.chat_read_one({ subject: "src/agent.ts" }));
});

test("a wait names the jobs and helpers it waits for", () => {
	const child = (id, kind, title) => ({ type: "child", id, name: id, kind, state: "running", title });
	const [t] = fx.turns({
		input: { id: "t" },
		events: [
			fx.running,
			child("bg_1", "background", "cargo test"),
			child("Reviewer", "subagent", "Review"),
			fx.start("w", "wait", ""),
		],
	});
	expect(viewTurn(t.turn, t.input).live).toMatchObject({ kind: "waiting", who: ["cargo test", "Reviewer"] });
});
