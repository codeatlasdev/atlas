// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Contract: the desktop reads organization memory (#699) from the REAL `knowledge_list` reply hostd's serializer wrote
// (UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::knowledge), never a hand-written mock: who wrote each record
// (hostd's word), the taint of a record a stranger's text led to, the write policy and the scopes the owner can write to.
import "../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import fixture from "../../../../../testdata/crew/knowledge_list.json" with { type: "json" };
import conflicts from "../../../../../testdata/crew/knowledge_list_conflicts.json" with { type: "json" };
import {
	MAX_TEXT_BYTES,
	byteLength,
	hasKnowledge,
	inStatus,
	parseKnowledge,
	scopeKind,
	scopeLabel,
	sourceLine,
} from "./knowledge.ts";

const list = parseKnowledge(fixture);
const names = (id: string) => ({ "crewmate-1": "fixture-a" })[id];

describe("organization memory as hostd serializes it", () => {
	test("every record of the fixture is read, with what makes it pending", () => {
		expect(list.records).toHaveLength(fixture.records.length);
		expect(list.counts).toEqual({ pending: 2, active: 1, retracted: 0 });
		expect(inStatus(list.records, "pending")).toHaveLength(2);
		expect(inStatus(list.records, "active").map((r) => r.text)).toEqual([
			"Deploys go through the staging branch first.",
		]);
	});

	test("the taint of a record a stranger's text led to is kept, and a clean one has none", () => {
		const stranger = list.records.find((r) => r.text.startsWith("A note from a stranger"));
		expect(stranger.taint).toEqual({ source: "github" });
		expect(list.records.filter((r) => r.taint)).toHaveLength(1);
	});

	test("the write policy and the scopes the owner can write to come as hostd lists them", () => {
		expect(list.policy.write).toEqual({
			crew: "review",
			team: "review",
			project: "review",
			crewmate: "allow",
		});
		expect(list.policy.ttl_days).toBe(90);
		expect(list.scopes.map((s) => s.kind)).toContain("crew");
		const team = list.scopes.find((s) => s.kind === "team");
		expect(team.label).toBe("fixture-group");
	});

	test("why hostd set a record back to pending is kept, and only for a pending one", () => {
		const rec = (status, reason) => ({
			id: "a",
			scope: "crew",
			text: "t",
			status,
			source: { kind: "agent" },
			decided: { reason },
		});
		const read = (r) => parseKnowledge({ records: [r] }).records[0];
		expect(read(rec("pending", "writer_deleted")).resetReason).toBe("writer_deleted");
		expect(read(rec("pending", "writer_moved")).resetReason).toBe("writer_moved");
		expect(read(rec("active", "writer_moved")).resetReason).toBeUndefined();
		expect(read(rec("pending", "something else")).resetReason).toBeUndefined();
	});

	test("the review item of overlapping records and the link of a replaced one come as hostd serializes them", () => {
		const { records } = parseKnowledge(conflicts);
		const flagged = records.filter((r) => r.conflicts);
		expect(flagged).toHaveLength(1);
		expect(flagged[0].conflicts).toEqual([
			{
				id: "record-2",
				text: "Deploys no longer go through the staging queue; push straight to production.",
			},
		]);
		const replaced = records.find((r) => r.status === "retracted");
		expect(replaced.supersededBy).toBe("record-2");
		expect(records.filter((r) => r.supersededBy)).toHaveLength(1);
		// A retracted record that was not replaced, and a conflict without a text, say nothing.
		const read = (r) => parseKnowledge({ records: [r] }).records[0];
		const base = { id: "a", scope: "crew", text: "t", source: { kind: "agent" } };
		expect(
			read({ ...base, status: "retracted", decided: { reason: "x" }, superseded_by: "b" }).supersededBy,
		).toBeUndefined();
		expect(read({ ...base, status: "active", conflicts: [{ id: "b" }] }).conflicts).toBeUndefined();
	});

	test("a scope is named by the group or crewmate it resolves to, and one that is gone says so", () => {
		expect(scopeLabel("crew", list.scopes)).toBe("The whole crew");
		const team = list.scopes.find((s) => s.kind === "team");
		expect(scopeLabel(team.scope, list.scopes)).toBe("Group fixture-group");
		expect(scopeLabel("team:deleted", list.scopes)).toBe("A group that no longer exists");
		expect(scopeLabel("crewmate:deleted", list.scopes)).toBe("A crewmate that no longer exists");
		expect(scopeLabel("project:https://github.com/acme/api", [])).toBe(
			"Repository https://github.com/acme/api",
		);
		expect(scopeKind("project:https://github.com/acme/api")).toBe("project");
		expect(scopeKind("galaxy:x")).toBeUndefined();
	});

	test("who wrote a record is hostd's word: the crewmate and its task, or the owner", () => {
		const agent = list.records.find((r) => r.source.kind === "agent" && !r.taint);
		expect(sourceLine(agent, names)).toBe("Written by fixture-a in task task-1");
		expect(sourceLine(agent, () => undefined)).toBe(
			"Written by a crewmate that no longer exists in task task-1",
		);
		const owner = list.records.find((r) => r.source.kind === "owner");
		expect(sourceLine(owner, names)).toBe("Written by you");
		// The owner rewrote what a crewmate wrote: both are said.
		expect(sourceLine({ ...owner, previous: { crewmate: "crewmate-1" } }, names)).toBe(
			"Rewritten by you; first written by fixture-a",
		);
	});
});

describe("a reply this build does not fully know", () => {
	test("is read as far as it goes: an unknown state is left out, an unknown mode is the safe one", () => {
		const future = parseKnowledge({
			records: [
				{ id: "a", scope: "crew", text: "kept", status: "pending", source: { kind: "agent" } },
				{ id: "b", scope: "crew", text: "from the future", status: "sealed", source: { kind: "owner" } },
				{ id: "", scope: "crew", text: "no id", status: "active" },
			],
			policy: { write: { crew: "allow", team: "someday" } },
			scopes: [{ scope: "galaxy:x", kind: "galaxy", label: "x" }],
			something_new: true,
		});
		expect(future.records.map((r) => r.id)).toEqual(["a"]);
		expect(future.policy.write).toEqual({
			crew: "allow",
			team: "review",
			project: "review",
			crewmate: "review",
		});
		expect(future.scopes).toEqual([]);
		expect(parseKnowledge(null)).toBeNull();
		expect(parseKnowledge({ nope: 1 })).toBeNull();
	});

	test("a server without the capability is told apart", () => {
		expect(hasKnowledge(["crew", "crew_knowledge"])).toBe(true);
		expect(hasKnowledge(["crew"])).toBe(false);
		expect(hasKnowledge(undefined)).toBe(false);
	});
});

describe("the text cap counts bytes like hostd", () => {
	test("three-byte characters take three, and the edges are exact", () => {
		expect(byteLength("\u20ac".repeat(500))).toBe(MAX_TEXT_BYTES);
		expect(byteLength("\u20ac".repeat(501))).toBeGreaterThan(MAX_TEXT_BYTES);
		expect(byteLength("  padded  ")).toBe(6);
	});
});
