// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";

const uiKit = await import("../../../../test/uiKit.ts");
await uiKit.useRealKit("NumberField", "Select", "Checkbox", "Button", "Date/TimeField");

const { flushSync, mount, unmount } = await import("svelte");
const { AutomationForm } = await import("./automationForm.svelte.ts");
const { default: AutomationFields } = await import("./AutomationFields.svelte");

// hostd's real serializer wrote this file (crates/atlas-host/src/crew/tests/start_gate.rs): `watch` carries
// `max_queued: 2`, `plain` none.
const fixture = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/trigger_limits.json"), "utf8"),
);
const trigger = (id) => fixture.triggers.find((t) => t.id === id);

function render(form, t) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(AutomationFields, { target, props: { form, trigger: t, limits: true } }));
	return { target, done: () => (unmount(app), target.remove()) };
}

const field = (target) => target.querySelector('[data-testid="limit-queued"] input');
// What an empty field means is said next to it (the kit's number field has no placeholder).
const note = (target) =>
	target
		.querySelector('[data-testid="limit-queued"]')
		.closest(".field-row")
		.querySelector(".none")
		?.textContent.trim() ?? "";

test("the field shows the limit the automation has, and typing or clearing it is what the form sends", () => {
	const form = new AutomationForm();
	form.load(trigger("watch"));
	const { target, done } = render(form, trigger("watch"));
	const input = field(target);
	expect(input).not.toBeNull();
	expect(input.value).toBe("2");

	input.value = "4";
	flushSync(() => input.dispatchEvent(new Event("input", { bubbles: true })));
	expect(form.toLimits().max_queued).toBe(4);

	input.value = "";
	flushSync(() => input.dispatchEvent(new Event("input", { bubbles: true })));
	expect(form.toLimits().max_queued).toBeNull();
	done();
});

test("an empty field says what hostd does for the kind: 1 for a clock or a chain, no limit for events and catch_up", () => {
	const form = new AutomationForm();
	form.load(trigger("plain"));
	const { target, done } = render(form, trigger("plain"));
	expect(field(target).value).toBe("");
	const placeholder = note.bind(null, target);

	// `plain` is an interval.
	const one = placeholder();
	expect(one).toContain("1");

	flushSync(() => (form.kind = "github"));
	const none = placeholder();
	expect(none).not.toBe(one);
	expect(none).not.toContain("1");

	flushSync(() => (form.kind = "crewmate"));
	expect(placeholder()).toBe(one);

	flushSync(() => (form.kind = "interval"));
	flushSync(() => (form.missed = "catch_up"));
	expect(placeholder()).toBe(none);
	done();
});

test("a server without the limits has no field", () => {
	const form = new AutomationForm();
	form.load(trigger("watch"));
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(AutomationFields, { target, props: { form, trigger: trigger("watch"), limits: false } }),
	);
	expect(field(target)).toBeNull();
	unmount(app);
	target.remove();
});

test("an interval cleared in its number field is a problem the form names, not 0 typed for the person", () => {
	const form = new AutomationForm();
	form.load(trigger("plain"));
	const { target, done } = render(form, trigger("plain"));
	const input = target.querySelector(".ca-nf input");
	expect(input.value).toBe(String(form.intervalValue));

	input.value = "";
	flushSync(() => input.dispatchEvent(new Event("input", { bubbles: true })));
	expect(form.intervalValue).toBeNull();
	expect(form.problem).toBe("interval");
	expect(input.value).toBe("");
	done();
});
