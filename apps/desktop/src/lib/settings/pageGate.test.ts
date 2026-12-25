// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { afterEach, expect, jest, test } from "bun:test";

const { flushSync, mount, unmount } = await import("svelte");
const { default: PageGate } = await import("./PageGate.svelte");
const { revealSetting } = await import("./reveal.ts");
const page = await import("../../../test/HeldPage.svelte");

// A test here replaces it to see what was scrolled; left there, later files scroll through this file's closure.
const scrollOfItsOwn = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "scrollIntoView");
let done;
afterEach(() => {
	done?.();
	if (scrollOfItsOwn) Object.defineProperty(HTMLElement.prototype, "scrollIntoView", scrollOfItsOwn);
	else delete HTMLElement.prototype.scrollIntoView;
});

function open() {
	const load = Promise.withResolvers();
	page.next.load = load.promise;
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(PageGate, { target, props: { page: page.default } }));
	done = () => (unmount(app), target.remove(), (done = undefined));
	return {
		target,
		load,
		busy: () => target.querySelector("[aria-busy]").getAttribute("aria-busy"),
		body: () => target.querySelector("[data-held], [data-shown]").style.visibility,
		spinner: () => target.querySelector('[role="status"]'),
		settled: async (how) => {
			load[how](new Error("refused"));
			for (let i = 0; i < 5; i++) await Promise.resolve();
			flushSync();
		},
	};
}

test("a page stays out of sight until what it loads has answered, and a refusal shows it too", async () => {
	for (const how of ["resolve", "reject"]) {
		const g = open();
		expect([g.body(), g.busy()]).toEqual(["hidden", "true"]);
		await g.settled(how);
		expect([g.body(), g.busy()]).toEqual(["", "false"]);
		done();
	}
});

test("a wait says it is loading only once it is long enough to look broken", async () => {
	jest.useFakeTimers();
	const g = open();
	jest.advanceTimersByTime(150);
	flushSync();
	expect(g.spinner()).toBeNull();
	jest.advanceTimersByTime(100);
	flushSync();
	expect(g.spinner()).not.toBeNull();
	await g.settled("resolve");
	expect(g.spinner()).toBeNull();
	jest.useRealTimers();
});

// A search result names a row that may be one of those still being loaded.
test("a searched row is scrolled to and flashed once the held page shows it", async () => {
	const g = open();
	const scrolled = [];
	HTMLElement.prototype.scrollIntoView = function () {
		scrolled.push([this.dataset.setting, g.body()]);
	};
	const revealed = revealSetting(
		() => g.target,
		"late-row",
		() => true,
	);
	await g.settled("resolve");
	await revealed;
	expect(scrolled).toEqual([["late-row", ""]]);
	expect(g.target.querySelector('[data-setting="late-row"]').classList.contains("flash")).toBe(true);
});
