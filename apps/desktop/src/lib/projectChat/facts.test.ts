// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The first screen of a project chat: only true things, and pressing one never sends.
import { expect, test } from "bun:test";
import { chosen, humanModel, modelLabel } from "#lib/chat/picker.ts";
import { defaultMode } from "#lib/chat/modes.ts";
import { promptFor } from "#lib/stores/agentIntegration.ts";
import { factsOf, readNumstat } from "./facts.ts";

const status = (entries, ab) => ({
	branch: "feat/coupon",
	upstream: "origin/feat/coupon",
	ab,
	entries: entries.map((path) => ({ path, x: ".", y: "M" })),
});

test("a folder with nothing true has no row", () => {
	expect(
		factsOf({ status: status([], "+0 -0"), pr: { number: 3, title: "t", state: "MERGED" } }, () => {}),
	).toEqual([]);
});

test("each row says its fact and writes its words; only the last conversation opens", () => {
	const written = [];
	let opened = 0;
	const facts = factsOf(
		{
			failed: { name: "api", line: "ECONNREFUSED" },
			status: status(["src/a.ts", "b.ts", "c.ts", "d.ts"], "+2 -0"),
			numstat: { "src/a.ts": { added: 4, removed: 1 } },
			past: { words: "Coupon", when: "1 day ago", engine: "Claude Code", open: () => opened++ },
		},
		(text) => written.push(text),
	);
	expect(facts.map((f) => f.kind)).toEqual(["service", "changes", "ahead", "chat"]);
	expect(facts[1].files[0]).toEqual({ path: "src/a.ts", name: "a.ts", added: 4, removed: 1 });
	expect(facts[1].more).toBe(1);
	for (const fact of facts) fact.onpick();
	expect(written).toHaveLength(3);
	expect(written[0]).toContain("ECONNREFUSED");
	expect(written[2]).toContain("feat/coupon");
	expect(opened).toBe(1);
});

test("numstat: lines per path, a binary file has none", () => {
	expect(readNumstat("4\t1\tsrc/a b.ts\0-\t-\tlogo.png\0")).toEqual({
		"src/a b.ts": { added: 4, removed: 1 },
	});
});

test("a model is said by its name before and after the engine reports it", () => {
	expect(humanModel("claude-opus-5-6")).toBe("Claude Opus 5.6");
	expect(humanModel("claude-haiku-5-5-20261001")).toBe("Claude Haiku 5.5");
	expect(humanModel("gpt-6")).toBeUndefined();
	const models = [{ id: "default", name: "Default (recommended)", resolved: "claude-opus-5-6" }];
	expect(chosen(models, "")?.id).toBe("default");
	expect(modelLabel(models, "")).toBe("Claude Opus 5.6");
	expect(modelLabel([], "claude-opus-5-6")).toBe("Claude Opus 5.6");
});

test("the default mode is said only for an engine whose default is known", () => {
	expect(defaultMode(["manual", "plan"])).toBe("manual");
	expect(defaultMode([])).toBeUndefined();
});

test("over a chat only the chat's own integration is offered", () => {
	const omp = { id: "omp", label: "omp", setup: "omp", state: "missing" };
	expect(promptFor([omp], () => false, "claude")).toBeNull();
	expect(promptFor([omp], () => false, "omp")).toBe(omp);
	expect(promptFor([omp], () => false)).toBe(omp);
});
