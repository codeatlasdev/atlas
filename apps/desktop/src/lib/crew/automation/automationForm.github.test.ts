// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { normalizeTask } from "#lib/crew/wire.ts";
import { AutomationForm } from "./automationForm.svelte.ts";

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/payloads.rs,
// UPDATE_FIXTURES=1): a task from GitHub and a GitHub automation with every field it can carry.
const fixture = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/github_origin.json"), "utf8"),
);

describe("a task that came from GitHub", () => {
	test("keeps its origin through the wire boundary", () => {
		const out = normalizeTask(fixture.task);
		expect(out.origin).toEqual(fixture.task.origin);
		expect(out.origin.kind).toBe("pr_review_comment");
		expect(out.origin.number).toBe(12);
		expect(out.origin.reply_comment_id).toBe(9001);
	});

	// #803: a task from a PR event carries the PR's number, branch and base.
	test("keeps the base and kind of a ci_passed task", () => {
		const out = normalizeTask(fixture.pr_task);
		expect(out.origin).toEqual(fixture.pr_task.origin);
		expect(out.origin.kind).toBe("ci_passed");
		expect(out.origin.base).toBe("main");
	});
});

// Incident guarded: the editor rebuilt a GitHub automation as {type, repo, events}, and
// `crewmate_triggers_set` replaces the whole list, so saving an edit reset `authors` to the default
// and `allow_auto` to false (and would drop `handle` and `assignee`).
describe("editing a GitHub automation", () => {
	test("hands back every field the form has no control for", () => {
		const form = new AutomationForm();
		form.load(fixture.trigger);
		expect(form.toKind()).toEqual(fixture.trigger.kind);
	});

	test("changes only what the user changed", () => {
		const form = new AutomationForm();
		form.load(fixture.trigger);
		form.githubEvents = new Set(["mention"]);
		form.githubRepo = " o/other ";
		expect(form.toKind()).toEqual({ ...fixture.trigger.kind, repo: "o/other", events: ["mention"] });
	});

	test("a new automation carries no stale fields, and another kind carries none either", () => {
		const fresh = new AutomationForm();
		fresh.kind = "github";
		fresh.githubRepo = "o/r";
		fresh.githubEvents = new Set(["release"]);
		expect(fresh.toKind()).toEqual({ type: "github", repo: "o/r", events: ["release"] });

		const form = new AutomationForm();
		form.load(fixture.trigger);
		form.kind = "interval";
		expect(form.toKind().type).toBe("interval");
		expect(form.toKind().authors).toBeUndefined();
	});
});

describe("the rules of a GitHub automation", () => {
	const rules = [
		{ field: "labels", op: "any_of", value: ["area: crew", "bug"] },
		{ field: "head_branch", op: "starts_with", value: ["fix/"] },
	];
	const loaded = () => {
		const f = new AutomationForm();
		f.load({
			id: "t",
			prompt: "p",
			enabled: true,
			kind: { type: "github", repo: "o/r", events: ["pr_opened"], filters: rules },
		});
		return f;
	};

	test("an edit shows the rules as typed text and sends them back as lists", () => {
		const f = loaded();
		expect(f.githubFilters[0]).toEqual({ field: "labels", op: "any_of", value: "area: crew, bug" });
		expect(f.toKind()).toMatchObject({ filters: rules });
	});

	test("a value written as one string by another client is shown, and goes back as a list", () => {
		const f = new AutomationForm();
		f.load({
			id: "t",
			prompt: "p",
			enabled: true,
			// @ts-expect-error the wire accepts one string
			kind: {
				type: "github",
				repo: "o/r",
				events: ["pr_opened"],
				filters: [{ field: "title", op: "contains", value: "crash" }],
			},
		});
		expect(f.githubFilters[0].value).toBe("crash");
		expect(f.toKind()).toMatchObject({ filters: [{ field: "title", op: "contains", value: ["crash"] }] });
	});

	test("no rule sends no filters key, and a rule without a value cannot be saved", () => {
		const f = new AutomationForm();
		f.kind = "github";
		f.prompt = "p";
		f.githubRepo = "o/r";
		f.toggleGithubEvent("pr_opened", true);
		expect("filters" in f.toKind()).toBe(false);
		f.addFilter();
		expect(f.problem).toBe("filters");
		expect(f.valid).toBe(false);
		f.githubFilters[0].value = " , ";
		expect(f.valid).toBe(false);
		f.githubFilters[0].value = "bug";
		expect(f.valid).toBe(true);
	});

	test("changing a rule's field picks an operator that field takes, and a draft rule takes true or false", () => {
		const f = loaded();
		f.setFilterField(0, "title");
		expect(f.githubFilters[0].op).toBe("contains");
		f.setFilterField(0, "draft");
		expect(f.githubFilters[0]).toMatchObject({ op: "is", value: "false" });
		f.githubFilters[0].value = "maybe";
		expect(f.valid).toBe(false);
	});
});

// #1322: the new comment event and its window.
describe("the new comment event of a GitHub automation", () => {
	const fresh = () => {
		const f = new AutomationForm();
		f.kind = "github";
		f.prompt = "p";
		f.githubRepo = "o/r";
		f.toggleGithubEvent("issue_comment", true);
		return f;
	};

	test("sends the event, and the window only when one is typed", () => {
		const f = fresh();
		expect(f.toKind()).toEqual({ type: "github", repo: "o/r", events: ["issue_comment"] });
		f.githubFollowDays = 30;
		expect(f.toKind()).toEqual({ type: "github", repo: "o/r", events: ["issue_comment"], follow_days: 30 });
	});

	test("an edit shows the window hostd stored and hands it back", () => {
		const f = new AutomationForm();
		f.load(fixture.trigger);
		expect(f.githubFollowDays).toBe(14);
		expect(f.toKind()).toEqual(fixture.trigger.kind);
	});

	test("a window hostd would refuse cannot be saved, and an empty one is fine", () => {
		const f = fresh();
		expect(f.valid).toBe(true);
		for (const bad of [-1, 366, 2.5]) {
			f.githubFollowDays = bad;
			expect(f.problem).toBe("follow_days");
			expect(f.valid).toBe(false);
		}
		f.githubFollowDays = 0;
		expect(f.valid).toBe(true);
		f.githubFollowDays = null;
		expect(f.valid).toBe(true);
	});
});
