// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";

// The one send rule of the message box, against the real component: an input method's Enter never sends, an empty
// draft never sends, the box keeps the cursor after a send, and Escape in an empty box (only) offers to stop the task.
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before the component loads.
const { flushSync, mount, unmount, tick } = await import("svelte");
const { default: Composer } = await import("./Composer.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

function setup(props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const calls = { sent: 0, stopped: 0 };
	const app = flushSync(() =>
		mount(Composer, {
			target,
			props: {
				value: "fix the build",
				placeholder: "Message",
				label: "Task prompt",
				onsend: () => calls.sent++,
				onstop: () => calls.stopped++,
				...props,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return { target, calls, box: target.querySelector("textarea") as HTMLTextAreaElement };
}

function key(el: Element, init: KeyboardEventInit & { keyCode?: number }) {
	const { keyCode, ...rest } = init;
	const e = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...rest });
	if (keyCode !== undefined) Object.defineProperty(e, "keyCode", { value: keyCode });
	el.dispatchEvent(e);
	return e;
}

describe("Enter", () => {
	test("sends a draft", () => {
		const { box, calls } = setup();
		const e = key(box, { key: "Enter" });
		expect(calls.sent).toBe(1);
		expect(e.defaultPrevented).toBe(true);
	});

	test("Shift+Enter is a new line, not a send", () => {
		const { box, calls } = setup();
		key(box, { key: "Enter", shiftKey: true });
		expect(calls.sent).toBe(0);
	});

	test("the Enter that picks an input-method candidate never sends (isComposing, or keyCode 229 where it is all the browser says)", () => {
		const { box, calls } = setup();
		const composing = key(box, { key: "Enter", isComposing: true });
		key(box, { key: "Enter", keyCode: 229 });
		expect(calls.sent).toBe(0);
		// And it is left to the input method: not swallowed.
		expect(composing.defaultPrevented).toBe(false);
	});

	test("an empty or blank draft sends nothing", () => {
		for (const value of ["", "  \n "]) {
			const { box, calls } = setup({ value });
			key(box, { key: "Enter" });
			expect(calls.sent).toBe(0);
			done?.();
			done = undefined;
		}
	});

	test("nothing goes while the box is busy", () => {
		const { box, calls } = setup({ busy: true });
		key(box, { key: "Enter" });
		expect(calls.sent).toBe(0);
	});

	test("the box keeps the cursor after the send button, too", async () => {
		const { target, box } = setup();
		target.querySelector("button[aria-label=Send]").dispatchEvent(new MouseEvent("click", { bubbles: true }));
		await tick();
		expect(document.activeElement).toBe(box);
	});
});

describe("Escape", () => {
	test("in an empty box stops the running task", () => {
		const { box, calls } = setup({ value: "" });
		const e = key(box, { key: "Escape" });
		expect(calls.stopped).toBe(1);
		expect(e.defaultPrevented).toBe(true);
	});

	test("with text in the box does nothing at all: the draft is the person's", () => {
		const { box, calls } = setup({ value: "half a thought" });
		const e = key(box, { key: "Escape" });
		expect(calls.stopped).toBe(0);
		expect(e.defaultPrevented).toBe(false);
		expect(box.value).toBe("half a thought");
	});

	test("with no task to stop there is nothing to offer", () => {
		const { box, calls } = setup({ value: "", onstop: undefined });
		key(box, { key: "Escape" });
		expect(calls.stopped).toBe(0);
	});

	test("an Escape that belongs to an input method does not offer it", () => {
		const { box, calls } = setup({ value: "" });
		key(box, { key: "Escape", isComposing: true });
		expect(calls.stopped).toBe(0);
	});
});

describe("Stop in the box", () => {
	const stopBtn = (t) => t.querySelector("button.box-stop");

	test("while the crewmate works and nothing is typed, the send arrow is a Stop that stops with no question", () => {
		const { target, calls } = setup({ working: true, value: "" });
		expect(target.querySelector("button[aria-label=Send]")).toBeNull();
		stopBtn(target).click();
		expect(calls.stopped).toBe(1);
	});

	test("typing brings the send arrow back: the draft is sent, never lost to a Stop", () => {
		const { target, calls } = setup({ working: true, value: "and then deploy" });
		expect(stopBtn(target)).toBeNull();
		target.querySelector("button[aria-label=Send]").click();
		expect(calls.sent).toBe(1);
		expect(calls.stopped).toBe(0);
	});

	test("an idle crewmate, or a task nobody can stop, has no Stop", () => {
		expect(stopBtn(setup({ working: false, value: "" }).target)).toBeNull();
		done();
		expect(stopBtn(setup({ working: true, value: "", onstop: undefined }).target)).toBeNull();
	});

	test("once asked it says Stopping… and neither the button nor Escape can ask again", () => {
		const { target, box, calls } = setup({ working: true, value: "", stopping: true });
		const b = stopBtn(target);
		expect(b.getAttribute("aria-label")).toBe("Stopping…");
		expect(b.disabled).toBe(true);
		b.click();
		key(box, { key: "Escape" });
		expect(calls.stopped).toBe(0);
	});

	test("there is no steer hint: Enter does one thing", () => {
		const { target, box } = setup({ working: true, value: "steer me" });
		box.dispatchEvent(new FocusEvent("focus", { bubbles: true }));
		flushSync();
		expect(target.querySelector(".steer-hint")).toBeNull();
	});
});

describe("disabled", () => {
	test("a box that cannot take a message is disabled and says why through its placeholder", () => {
		const { box, target } = setup({ disabled: true, placeholder: "The crew server is offline" });
		expect(box.disabled).toBe(true);
		expect(box.placeholder).toBe("The crew server is offline");
		expect(target.querySelector("button[aria-label=Send]").disabled).toBe(true);
	});
});
