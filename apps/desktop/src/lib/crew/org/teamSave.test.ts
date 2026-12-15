// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { planTeamSave } from "./teamSave.ts";

const team = { name: "Reviewers", mission: "Review PRs" };
const draft = (over = {}) => ({
	name: "Reviewers",
	mission: "Review PRs",
	rules: '[{"id":"no-deploy"}]',
	budget: "",
	// What hostd had when the dialog opened; null: reading the policy failed.
	loaded: { rules: '[{"id":"no-deploy"}]', budget: "" },
	...over,
});

// Incident: a failed read of a team's policy left the rule and budget boxes empty and Save enabled; renaming the team
// then sent `crew_policy_set` with [] and {}, which erased the team's deny rules and budget without a word.
describe("saving a team never writes a policy it did not read", () => {
	test("a rename with a policy that could not be read sends no policy", () => {
		const plan = planTeamSave(team, draft({ name: "Code reviewers", rules: "", loaded: null }));
		expect(plan).toEqual({ change: { name: "Code reviewers" }, policy: null });
	});

	test("typing into the boxes of a policy that could not be read still sends nothing", () => {
		const plan = planTeamSave(team, draft({ rules: "[]", loaded: null }));
		expect(plan.policy).toBeNull();
	});

	test("a rename alone leaves a policy that was read untouched", () => {
		const plan = planTeamSave(team, draft({ name: "Code reviewers" }));
		expect(plan).toEqual({ change: { name: "Code reviewers" }, policy: null });
	});

	test("an edited rule list is sent whole, with the budget as it stands", () => {
		const plan = planTeamSave(team, draft({ rules: "[]", budget: '{"tasks_per_day": 3}' }));
		expect(plan.policy).toEqual({ rules: [], budget: { tasks_per_day: 3 } });
	});

	test("emptying the boxes of a policy that was read clears it, on purpose", () => {
		const plan = planTeamSave(team, draft({ rules: "", budget: "" }));
		expect(plan.policy).toEqual({ rules: [], budget: {} });
	});

	test("mission changes are sent, with an emptied mission as null", () => {
		expect(planTeamSave(team, draft({ mission: "" })).change).toEqual({ mission: null });
		expect(planTeamSave(team, draft({ mission: " New " })).change).toEqual({ mission: "New" });
	});

	test("JSON that does not parse or has the wrong shape is refused before anything is sent", () => {
		expect(planTeamSave(team, draft({ rules: "[" }))).toEqual({ error: "json_invalid" });
		expect(planTeamSave(team, draft({ rules: "{}" }))).toEqual({ error: "json_shape" });
		expect(planTeamSave(team, draft({ budget: "[]" }))).toEqual({ error: "json_shape" });
		expect(planTeamSave(team, draft({ budget: "null" }))).toEqual({ error: "json_shape" });
	});

	test("broken JSON in a box that was not touched does not block a rename", () => {
		const plan = planTeamSave(team, draft({ name: "X", rules: "[", loaded: { rules: "[", budget: "" } }));
		expect(plan).toEqual({ change: { name: "X" }, policy: null });
	});
});
