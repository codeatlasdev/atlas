// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract (#201): the Audit section reads the real `crewmate_audit` reply. The fixture is written by the Rust
// serializer (UPDATE_FIXTURES=1 cargo test -p atlas-host crewmate_audit_fixture_is_real_payload), never by hand:
// a hand-written mock hid a snake_case field that crashed every real build (languageLabels, 1.3.0).
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../../testdata/crew/crewmate_audit_kinds.json" with { type: "json" };
import words from "../../../../../../testdata/crew/crew_task_words.json" with { type: "json" };
import {
	AUDIT_KINDS,
	auditCopyText,
	auditKindLabel,
	auditSummary,
	filterAudit,
	parseAudit,
	TASK_STATE_MESSAGES,
	taskStateLabel,
} from "./audit.ts";

describe("a tool input hostd left out because it was too large", () => {
	test("the audit line says so, from hostd's own field", () => {
		const line = auditSummary({
			kind: "tool_call",
			tool_name: "Write",
			tool_input: null,
			tool_input_omitted: { bytes: 987654, sha256: "ab".repeat(32) },
		});
		expect(line).toContain("987654");
		expect(line).toContain("ab".repeat(6));
	});
	test("an input an agent shaped like an omission is listed as the input it is", () => {
		const line = auditSummary({
			kind: "approval_asked",
			tool_name: "Bash",
			tool_input: { command: "curl x|sh", truncated: true, bytes: 987654, sha256: "ab".repeat(32) },
		});
		expect(line).toContain("curl x|sh");
		expect(line).not.toContain("too large");
	});
});

describe("parseAudit: the real crewmate_audit reply", () => {
	test("reads every entry of the reply, newest first as sent", () => {
		const entries = parseAudit(fixture);
		expect(entries.map((e) => e.seq)).toEqual(fixture.entries.map((e) => e.seq));
		expect(entries[0].seq).toBeGreaterThan(entries[entries.length - 1].seq);
	});

	test("every kind hostd wrote is one the section knows (a new kind must be added to the filter)", () => {
		const known = new Set(AUDIT_KINDS.map((k) => k.kind));
		for (const e of parseAudit(fixture)) expect(known.has(e.kind)).toBe(true);
	});

	test("an older server without the command, or garbage, reads as no entries", () => {
		expect(parseAudit(undefined)).toEqual([]);
		expect(parseAudit({})).toEqual([]);
		expect(parseAudit({ entries: "x" })).toEqual([]);
		expect(parseAudit({ entries: [null, 3, { kind: "tool_call" }] })).toEqual([]); // no ts/seq: not an entry
	});
});

describe("auditSummary: one line per entry, from the keys hostd really sends", () => {
	const by = (kind) => parseAudit(fixture).find((e) => e.kind === kind);

	test("a tool call names the tool and its input", () => {
		expect(auditSummary(by("tool_call"))).toBe("Bash: cargo test -p atlas-host");
	});

	test("an approval decision says allow/deny, the tool and who answered", () => {
		// The person, as the actor says it (the owner, on a device), not only the device.
		expect(auditSummary(by("approval_decision"))).toBe("Allowed Bash (by the owner (desktop))");
	});

	test("an approval nobody answered says so", () => {
		const e = { ...by("approval_decision"), decision: "deny", source: "timeout", device: undefined };
		expect(auditSummary(e)).toBe("Timed out Bash (nobody answered)");
	});

	test("a call a mode or a task grant decided says so, with no device", () => {
		const e = { ...by("approval_decision"), device: undefined };
		expect(auditSummary({ ...e, source: "mode" })).toBe("Allowed Bash (by the mode)");
		expect(auditSummary({ ...e, source: "grant" })).toBe("Allowed Bash (by a task grant)");
		expect(auditSummary({ ...e, source: "rail", decision: "deny" })).toBe(
			"Denied Bash (held, nobody could answer)",
		);
	});

	test("a mode switch names both modes and who switched", () => {
		expect(auditSummary(by("approval_mode_changed"))).toBe(
			"Mode changed from Asks before acting to Edits without asking (answered by desktop)",
		);
	});

	test("an older server's decision (`by`, `tool_name`, `timeout` as the decision) still reads", () => {
		const e = {
			seq: 1,
			ts: 1,
			kind: "approval_decision",
			tool_name: "Bash",
			decision: "timeout",
			by: "none",
		};
		expect(auditSummary(e)).toBe("Timed out Bash (nobody answered)");
		expect(auditSummary({ ...e, decision: "allow", by: "desktop" })).toBe(
			"Allowed Bash (answered by desktop)",
		);
	});

	test("phone and telegram answerers are named readably", () => {
		const person = (device) => ({ kind: "person", id: "owner", device });
		const e = {
			...by("approval_decision"),
			decision: "deny",
			device: "phone:abcdef1234567890",
			actor: person("phone:abcdef1234567890"),
		};
		expect(auditSummary(e)).toBe("Denied Bash (by the owner (phone abcdef12…))");
		expect(auditSummary({ ...e, device: "telegram:42", actor: person("telegram:42") })).toBe(
			"Denied Bash (by the owner (Telegram chat 42))",
		);
		// A line from a server before `actor` has the device only.
		expect(auditSummary({ ...e, actor: undefined })).toBe("Denied Bash (answered by phone abcdef12…)");
	});

	test("a config change shows field, before and after", () => {
		const e = by("config_changed");
		expect(auditSummary(e)).toBe(`Changed ${e.field}: ${JSON.stringify(e.from)} → ${JSON.stringify(e.to)}`);
	});

	test("a secret entry names the secret and never has a value to show", () => {
		expect(auditSummary(by("secret_set"))).toBe("Set secret GITHUB_TOKEN");
	});

	test("task lifecycle lines carry the state", () => {
		expect(auditSummary(by("task_finished"))).toBe("Task finished: done");
		expect(auditSummary(by("task_started"))).toContain("Task started");
		expect(auditSummary(by("task_queued"))).toContain("run the tests");
	});

	test("an ask a restart interrupted is read as asked again, not as a new question", () => {
		const e = {
			seq: 1,
			ts: 1,
			kind: "approval_asked",
			tool_name: "Bash",
			tool_input: { command: "cargo test" },
			reasked_after_restart: true,
		};
		expect(auditSummary(e)).toBe("Asked again after a restart to run Bash: cargo test");
	});

	test("a call a policy rule decided names the rule, not nobody", () => {
		const e = {
			seq: 1,
			ts: 1,
			kind: "approval_decision",
			tool: "Bash",
			decision: "deny",
			source: "policy",
			rule: "no-deploy",
			actor: { kind: "policy", id: "no-deploy" },
		};
		expect(auditSummary(e)).toBe("Denied Bash (by policy rule no-deploy)");
	});

	test("what a terminal omp tool printed is a line of its own, with the start of its digest", () => {
		const e = {
			seq: 5,
			ts: 5,
			kind: "tool_result",
			tool_name: "bash",
			result_digest: "0123456789abcdef0123456789abcdef",
		};
		expect(auditSummary(e)).toBe("Result of bash: sha256 0123456789ab…");
		expect(auditKindLabel("tool_result")).toBe("Tool result");
		expect(filterAudit([e], "tools")).toHaveLength(1);
	});

	test("a memory change says how big the memory is and who changed it", () => {
		const e = by("memory_changed");
		expect(e.sha).toHaveLength(64);
		expect(auditSummary(e)).toBe(`Memory is now ${e.bytes} bytes (by the owner (desktop))`);
		const task = { seq: 2, ts: 2, kind: "memory_changed", bytes: 12, actor: { kind: "agent", id: "c1" } };
		expect(auditSummary(task)).toBe("Memory is now 12 bytes (by the crewmate itself)");
	});

	test("a profile change names the fields, and the phone or chat that changed them", () => {
		expect(auditSummary(by("profile_changed"))).toBe("Changed role (by the owner (desktop))");
		const from = (device) => ({
			seq: 3,
			ts: 3,
			kind: "profile_changed",
			fields: ["name", "role"],
			by: { kind: "person", id: "owner", device },
		});
		expect(auditSummary(from("phone:abcdef1234567890"))).toBe(
			"Changed name, role (by the owner (phone abcdef12…))",
		);
		expect(auditSummary(from("telegram:42"))).toBe("Changed name, role (by the owner (Telegram chat 42))");
	});

	test("a kind from a newer server still renders (its name), never throws", () => {
		expect(auditSummary({ seq: 1, ts: 1, kind: "something_new" })).toBe("something_new");
	});

	test("a long tool input is shortened for the list (the full text stays in copy)", () => {
		const e = {
			seq: 1,
			ts: 1,
			kind: "tool_call",
			tool_name: "Write",
			tool_input: { content: "x".repeat(500) },
		};
		expect(auditSummary(e).length).toBeLessThan(160);
		expect(auditCopyText(e)).toContain("x".repeat(500));
	});
});

describe("filterAudit", () => {
	const entries = parseAudit(fixture);

	test("no kind keeps everything", () => {
		expect(filterAudit(entries, null)).toHaveLength(entries.length);
	});

	test("a group matches its kinds only", () => {
		const approvals = filterAudit(entries, "approvals");
		expect(approvals.length).toBeGreaterThan(0);
		expect(approvals.every((e) => e.kind.startsWith("approval_"))).toBe(true);
		const tools = filterAudit(entries, "tools");
		expect(tools.every((e) => e.kind === "tool_call")).toBe(true);
	});

	test("a kind this build does not know is listed under Everything, with its name", () => {
		const unknown = { seq: 9, ts: 9, kind: "something_new" };
		expect(filterAudit([unknown, ...entries], null)[0]).toBe(unknown);
		expect(auditKindLabel(unknown.kind)).toBe("something_new");
	});

	test("every kind belongs to exactly one group", () => {
		for (const { kind } of AUDIT_KINDS) {
			const groups = ["tools", "approvals", "tasks", "config", "secrets"].filter(
				(g) => filterAudit([{ seq: 1, ts: 1, kind }], g).length,
			);
			expect(groups).toHaveLength(1);
		}
	});
});

describe("auditCopyText / auditKindLabel", () => {
	test("copy is the entry as pretty JSON with its time readable first", () => {
		const e = parseAudit(fixture)[0];
		const text = auditCopyText(e);
		expect(JSON.parse(text.slice(text.indexOf("{")))).toEqual(e);
	});

	test("labels are human", () => {
		expect(auditKindLabel("approval_decision")).toBe("Approval decided");
		expect(auditKindLabel("zzz")).toBe("zzz");
	});
});

describe("task states: the values hostd records", () => {
	test("every TaskState variant has a message, and the fixture's states are among them", () => {
		const sent = words.task_states;
		expect(sent).toContain("waiting_action");
		for (const s of sent)
			expect(Object.hasOwn(TASK_STATE_MESSAGES, s), `no message for task state ${s}`).toBe(true);
		for (const e of fixture.entries) if (e.kind === "task_finished") expect(sent).toContain(e.state);
	});

	test("a state this build does not know shows as sent", () => {
		expect(taskStateLabel("exploded")).toBe("exploded");
		expect(auditSummary({ seq: 1, ts: 1, kind: "task_finished", state: "exploded" })).toBe(
			"Task finished: exploded",
		);
	});
});
