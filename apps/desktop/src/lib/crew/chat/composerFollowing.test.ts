// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";

// The line above the box that names the finished task the next message continues, against the real component: it shows the
// task whole (the box clips it with CSS, nothing cuts it mid-word), its ✕ says so to the owner, and without a task there is no line.
// Dynamic imports on purpose: the Svelte loader registered by test/setup.ts must exist before these modules load.
const { flushSync, mount, unmount } = await import("svelte");
const { default: Composer } = await import("./Composer.svelte");

let done: (() => void) | undefined;
afterEach(() => {
	done?.();
	done = undefined;
});

function setup(props = {}) {
	const target = document.createElement("div");
	document.body.append(target);
	const calls = { unfollowed: 0 };
	const app = flushSync(() =>
		mount(Composer, {
			target,
			props: {
				value: "",
				placeholder: "Message",
				label: "Task prompt",
				onsend: () => {},
				onunfollow: () => calls.unfollowed++,
				...props,
			},
		}),
	);
	done = () => (unmount(app), target.remove());
	return { target, calls };
}

describe("the follow-up line", () => {
	test("names the whole task and its ✕ drops it", () => {
		const long = 'Edit README.md: append a second line saying "Run the tests with bun test before you push"';
		const { target, calls } = setup({ following: long });
		const line = target.querySelector("[data-following]");
		expect(line.textContent).toContain(`Following up on: ${long}`);
		line.querySelector("button[aria-label='Stop following up']").click();
		expect(calls.unfollowed).toBe(1);
	});

	test("no task, no line", () => {
		const { target } = setup();
		expect(target.querySelector("[data-following]")).toBeNull();
	});
});
