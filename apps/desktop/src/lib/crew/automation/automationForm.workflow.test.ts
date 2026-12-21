// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { AutomationForm } from "./automationForm.svelte.ts";

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/automations.rs, UPDATE_FIXTURES=1): the
// reply of `crewmate_list` for a crewmate whose automations watch `workflow_run` and `deployment_status`.
const fixture = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/trigger_workflow_events.json"), "utf8"),
);
const trigger = (id) => fixture.triggers.find((t) => t.id === id);
const loaded = (id) => {
	const f = new AutomationForm();
	f.load(trigger(id));
	return f;
};

describe("editing an automation of a deploy or a workflow", () => {
	test("every one hostd stored goes back as it was when nothing is edited", () => {
		for (const t of fixture.triggers) {
			const form = new AutomationForm();
			form.load(t);
			expect(form.toKind()).toEqual(t.kind);
			expect(form.valid).toBe(true);
		}
	});

	test("the rules show as typed: the field, the operator and every alternative", () => {
		const form = loaded("broken-deploy");
		expect(form.githubFilters).toEqual([
			{ field: "environment", op: "is_one_of", value: "production, staging" },
			{ field: "state", op: "none_of", value: "in_progress, queued" },
			{ field: "conclusion", op: "is_one_of", value: "failure, timed_out" },
		]);
		expect([...form.githubEvents]).toEqual(["deployment_status", "workflow_run", "issue_opened"]);
	});

	test("an edit keeps the fields the form shows no control for (authors, allow_auto)", () => {
		const form = loaded("broken-deploy");
		form.githubFilters[2].value = "failure";
		const kind = form.toKind();
		expect(kind.authors).toEqual(["owner", "member"]);
		expect(kind.allow_auto).toBe(true);
		expect(kind.filters[2]).toEqual({ field: "conclusion", op: "is_one_of", value: ["failure"] });
		expect(kind.filters.slice(0, 2)).toEqual(trigger("broken-deploy").kind.filters.slice(0, 2));
	});

	test("an automation with no rule sends none: the default (success only) is hostd's", () => {
		const form = loaded("plain");
		expect(form.hasFilter("conclusion")).toBe(false);
		expect(form.hasFilter("state")).toBe(false);
		expect(form.toKind().filters).toBeUndefined();
		form.addFilter();
		expect(form.githubFilters[0].field).toBe("workflow");
		form.setFilterField(0, "conclusion");
		form.githubFilters[0].value = "failure";
		expect(form.hasFilter("conclusion")).toBe(true);
		expect(form.toKind().filters).toEqual([{ field: "conclusion", op: "is_one_of", value: ["failure"] }]);
	});

	test("the rule of a field an event is not ticked for keeps showing, so editing it is possible", () => {
		const form = loaded("after-deploy");
		form.githubEvents = new Set(["issue_opened"]);
		expect(form.filterFieldsFor("workflow")).toContain("workflow");
		expect(form.filterFieldsFor("head_branch")).toContain("workflow");
		expect(form.toKind().filters).toEqual(trigger("after-deploy").kind.filters);
	});
});

describe("building one from nothing", () => {
	const fresh = (events) => {
		const f = new AutomationForm();
		f.kind = "github";
		f.githubRepo = "o/r";
		f.githubEvents = new Set(events);
		return f;
	};

	test("the fields of an event are offered only while it is ticked", () => {
		const issue = fresh(["issue_opened"]);
		for (const f of ["workflow", "conclusion", "environment", "state"])
			expect(issue.filterFieldsFor()).not.toContain(f);

		const run = fresh(["workflow_run"]);
		expect(run.filterFieldsFor()).toEqual(expect.arrayContaining(["workflow", "conclusion", "head_branch"]));
		expect(run.filterFieldsFor()).not.toContain("environment");
		expect(run.filterFieldsFor()).not.toContain("state");

		const deploy = fresh(["deployment_status"]);
		expect(deploy.filterFieldsFor()).toEqual(expect.arrayContaining(["environment", "state", "head_branch"]));
		expect(deploy.filterFieldsFor()).not.toContain("workflow");
	});

	test("the first rule is the workflow of a run, then the environment of a deploy, the acceptance case in two rules", () => {
		const form = fresh(["workflow_run"]);
		form.addFilter();
		expect(form.githubFilters[0]).toEqual({ field: "workflow", op: "is_one_of", value: "" });
		form.githubFilters[0].value = "deploy.yml";
		form.addFilter();
		form.setFilterField(1, "head_branch");
		form.githubFilters[1].op = "is_one_of";
		form.githubFilters[1].value = "main";
		expect(form.toKind()).toEqual({
			type: "github",
			repo: "o/r",
			events: ["workflow_run"],
			filters: [
				{ field: "workflow", op: "is_one_of", value: ["deploy.yml"] },
				{ field: "head_branch", op: "is_one_of", value: ["main"] },
			],
		});

		const deploy = fresh(["deployment_status"]);
		deploy.addFilter();
		expect(deploy.githubFilters[0]).toMatchObject({ field: "environment", op: "is_one_of" });
	});

	test("a rule with no value is the problem the dialog names, as before", () => {
		const form = fresh(["workflow_run"]);
		form.prompt = "p";
		form.addFilter();
		expect(form.problem).toBe("filters");
		form.githubFilters[0].value = "deploy.yml, ";
		expect(form.problem).toBeNull();
	});
});
