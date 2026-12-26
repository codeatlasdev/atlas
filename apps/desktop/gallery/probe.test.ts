// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A drawing that never stops (a crewmate's face) must not hide a dead button, nor keep the page from ever being still.
import "../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";

// Imported after the DOM exists: the probe starts watching the document as it loads.
const { settle, signature } = await import("./probe.ts");
// happy-dom has no Web Animations: the page here runs none.
document.getAnimations ??= () => [];

let stop: (() => void) | undefined;
afterEach(() => {
	stop?.();
	stop = undefined;
	document.body.innerHTML = "";
});

/** A page with one button that does nothing, a drawing that says it is animated, and an icon that does not. */
function page() {
	document.body.innerHTML = `
		<button>Does nothing</button>
		<svg data-animated><g class="body" transform="translate(0 0)"><ellipse rx="150"></ellipse></g></svg>
		<svg class="icon"><path d="M0 0h1"></path></svg>`;
	const [body, eye] = [document.querySelector(".body"), document.querySelector("ellipse")];
	let n = 0;
	/** One frame of the drawing. */
	const frame = () => {
		n++;
		body.setAttribute("transform", `translate(0 ${n % 7})`);
		eye.setAttribute("rx", String(150 + (n % 5)));
	};
	return { frame, button: document.querySelector("button") };
}

/** Whether pressing changed what a person could see, as the runner asks (`dead-control` when it did not). */
function pressed(frame: () => void, button: Element) {
	const before = signature();
	button.click();
	frame();
	return signature() !== before;
}

describe("next to a drawing that never stops", () => {
	test("a button that does nothing is seen to do nothing", () => {
		const { frame, button } = page();
		expect(pressed(frame, button)).toBe(false);
	});

	test("an icon that changes, and a piece the drawing gains, still count", () => {
		const { frame, button } = page();
		button.onclick = () => document.querySelector(".icon path").setAttribute("d", "M0 0h2");
		expect(pressed(frame, button)).toBe(true);
		button.onclick = () => document.querySelector(".body").append(document.createElement("circle"));
		expect(pressed(frame, button)).toBe(true);
	});

	test("the page still comes to rest", async () => {
		const { frame } = page();
		// A real interval: what is measured is the probe's own wait against a drawing that goes on.
		const timer = setInterval(frame, 10);
		stop = () => clearInterval(timer);
		const at = performance.now();
		await settle(() => 0, 100, 2000);
		expect(performance.now() - at).toBeLessThan(1000);
	});
});
