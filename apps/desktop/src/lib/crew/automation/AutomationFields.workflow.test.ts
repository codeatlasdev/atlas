// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

await (
	await import("../../../../test/uiKit.ts")
).useRealKit("Select", "Checkbox", "TextField", "NumberField");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { AutomationForm } = await import("./automationForm.svelte.ts");
const { default: AutomationFields } = await import("./AutomationFields.svelte");

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/automations.rs).
const fixture = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/trigger_workflow_events.json"), "utf8"),
);
const trigger = (id) => fixture.triggers.find((t) => t.id === id);

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});
const settle = async () => {
	for (let i = 0; i < 5; i++) await tick();
	flushSync();
};
async function render(id) {
	const form = new AutomationForm();
	if (id) form.load(trigger(id));
	else {
		form.kind = "github";
		form.githubRepo = "o/r";
	}
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(AutomationFields, { target, props: { form, trigger: id ? trigger(id) : null } }),
	);
	done = () => unmount(app);
	await settle();
	return { form, target };
}
// The kit's checkbox: a native input and a `label[for]` beside it.
const box = (target, label) => {
	const l = [...target.querySelectorAll("label")].find((x) => x.textContent.trim() === label);
	return l && target.querySelector(`#${CSS.escape(l.htmlFor)}`);
};
const hints = (target) =>
	[...target.querySelectorAll(".hint")].map((h) => h.textContent.replace(/\s+/g, " ").trim());

test("both events are on the list and ticked for an automation that has them", async () => {
	const { form, target } = await render("plain");
	expect(box(target, "Workflow finished").checked).toBe(true);
	expect(box(target, "Deploy finished").checked).toBe(true);
	expect(box(target, "Issue opened").checked).toBe(false);
	expect(form.githubEvents.has("workflow_run")).toBe(true);
});

test("a new automation has neither event ticked", async () => {
	const { target } = await render(null);
	expect(box(target, "Workflow finished").checked).toBe(false);
	expect(box(target, "Deploy finished").checked).toBe(false);
});

test("ticking Workflow finished says what starts a task and that, with no Conclusion rule, only success does", async () => {
	const { form, target } = await render(null);
	box(target, "Workflow finished").click();
	await settle();
	expect(form.githubEvents.has("workflow_run")).toBe(true);
	const said = hints(target).join(" | ");
	expect(said).toContain("workflow run of this repository ends");
	expect(said).toContain("only a run that ended with success starts a task");
	expect(said).not.toContain("only a deploy that succeeded");

	box(target, "Deploy finished").click();
	await settle();
	expect(hints(target).join(" | ")).toContain("only a deploy that succeeded starts a task");
});

test("a Conclusion rule replaces the default and the editor says so", async () => {
	const { target } = await render("broken-deploy");
	const said = hints(target).join(" | ");
	expect(said).toContain("Your Conclusion rule replaces the default");
	expect(said).toContain("Your State rule replaces the default");
	expect(said).not.toContain("only a run that ended with success starts a task");
});

test("the new rule of a workflow automation is a Workflow rule, typed in a kit field, and the form sends it", async () => {
	const { form, target } = await render(null);
	box(target, "Workflow finished").click();
	await settle();
	[...target.querySelectorAll("button")].find((b) => b.textContent.trim() === "Add a rule").click();
	await settle();
	expect(form.githubFilters[0].field).toBe("workflow");

	const input = target.querySelector(".filter-row input");
	expect(input.placeholder).toBe("name or file, e.g. deploy.yml");
	// The kit's field, not a bare input.
	expect(input.closest(".rule-value")?.querySelector(".ca-tf, [class*='ca-tf']")).not.toBeNull();
	input.value = "deploy.yml";
	flushSync(() => input.dispatchEvent(new Event("input", { bubbles: true })));
	expect(form.toKind().filters).toEqual([{ field: "workflow", op: "is_one_of", value: ["deploy.yml"] }]);
});
