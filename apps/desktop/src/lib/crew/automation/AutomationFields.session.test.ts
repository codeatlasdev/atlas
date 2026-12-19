// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, expect, test } from "bun:test";

await (await import("../../../../test/uiKit.ts")).useRealKit("Select");
const { flushSync, mount, unmount, tick } = await import("svelte");
const { AutomationForm } = await import("./automationForm.svelte.ts");
const { default: AutomationFields } = await import("./AutomationFields.svelte");

// The Conversation choice of an automation (#1323): one conversation per issue is offered to a GitHub automation of a server that
// has it, and to nobody else (hostd refuses the word on an automation with no issue or pull request).
let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
	document.body.innerHTML = "";
});

async function render(form, props) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() =>
		mount(AutomationFields, { target, props: { form, trigger: null, session: true, ...props } }),
	);
	done = () => unmount(app);
	await tick();
	flushSync();
	return target;
}
const settle = async () => {
	for (let i = 0; i < 5; i++) await tick();
	flushSync();
};
const choices = async (t) => {
	t.querySelector(".session-select button").click();
	await settle();
	return [...document.querySelectorAll('[role="option"]')];
};

test("a GitHub automation on a server that has it offers one conversation per issue, and the form sends it", async () => {
	const form = new AutomationForm();
	form.kind = "github";
	const t = await render(form, { sessionSubject: true });
	const options = await choices(t);
	expect(options.map((o) => o.textContent.trim())).toEqual([
		"Same as the crewmate",
		"A new conversation for each task",
		"Carry on the last conversation",
		"One conversation per issue or chat",
	]);
	options[3].click();
	await settle();
	expect(form.session).toBe("per_subject");
	expect(form.toSession()).toBe("per_subject");
	expect(t.textContent).toContain("whichever automation of this crewmate handles it");
});

test("a schedule, or a server without the capability, does not offer it", async () => {
	const form = new AutomationForm();
	const schedule = await render(form, { sessionSubject: true });
	expect((await choices(schedule)).map((o) => o.textContent.trim())).not.toContain(
		"One conversation per issue or chat",
	);
	done();
	document.body.innerHTML = "";

	const github = new AutomationForm();
	github.kind = "github";
	const old = await render(github, { sessionSubject: false });
	expect((await choices(old)).map((o) => o.textContent.trim())).not.toContain(
		"One conversation per issue or chat",
	);
});

test("an automation that already says per_subject keeps showing it", async () => {
	const form = new AutomationForm();
	form.session = "per_subject";
	const t = await render(form, { sessionSubject: true });
	expect(t.querySelector(".session-select button").textContent).toContain(
		"One conversation per issue or chat",
	);
});
