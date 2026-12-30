// @ts-nocheck bun test runtime types are not part of the app tsconfig
// An agent that looks at a screen types steps by hand: they run in the order given, on the control it meant, and a step
// that cannot be done says what is there instead of leaving it to guess.
import "../test/setup.ts";
import { afterAll, afterEach, beforeAll, describe, expect, test } from "bun:test";

// Imported after the DOM exists: the probe starts watching the document as it loads.
const probe = await import("./probe.ts");
const { pick, plan, walk } = await import("./see.ts");

// happy-dom lays nothing out: everything is one size and showing.
const { getBoundingClientRect, checkVisibility } = Element.prototype;
beforeAll(() => {
	Element.prototype.getBoundingClientRect = () => new DOMRect(0, 0, 40, 20);
	Element.prototype.checkVisibility = () => true;
	window.__gallery = { ...probe, settle: async () => {} };
});
afterAll(() => {
	Object.assign(Element.prototype, { getBoundingClientRect, checkVisibility });
	delete window.__gallery;
});
afterEach(() => (document.body.innerHTML = ""));

/** The browser's part, on this document: what the page's functions read and find is real. */
const tab = {
	evaluate: async (read, arg) => read(arg),
	element: async (find, arg) => {
		const e = find(arg);
		return e
			? {
					click: async () => e.click(),
					fill: async (text) => {
						e.value = text;
						e.dispatchEvent(new Event("input", { bubbles: true }));
					},
				}
			: null;
	},
	press: async (key) =>
		void document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true })),
};

/** A screen with a button that opens a form, whose answer comes a moment later. */
function screen() {
	document.body.innerHTML = `<button id="new">New crewmate</button><button disabled>Recruit all</button><main></main>`;
	const main = document.querySelector("main");
	document.querySelector("#new").onclick = () => {
		main.innerHTML = `<label>Name <input type="text"></label><button>Recruit</button>`;
		main.querySelector("button").onclick = () => {
			const name = main.querySelector("input").value;
			setTimeout(() => (main.innerHTML = `<p>${name} is on the crew</p>`), 60);
		};
	};
}

describe("the command line", () => {
	test("steps keep the order they were typed in, whatever their kind", () => {
		const { scene, steps } = plan([
			"crew",
			"--click",
			"A",
			"--type",
			"Name=a=b",
			"--click",
			"B",
			"--wait",
			"done",
		]);
		expect(scene).toBe("crew");
		expect(steps).toEqual([
			{ do: "click", what: "A" },
			{ do: "type", what: "Name", text: "a=b" },
			{ do: "click", what: "B" },
			{ do: "wait", what: "done" },
		]);
	});

	test("the narrow state is a narrow window, unless a size is given", () => {
		expect(plan(["crew", "--state", "narrow"]).size).toEqual({ width: 700, height: 620 });
		expect(plan(["crew", "--state", "narrow", "--size", "900x500"]).size).toEqual({
			width: 900,
			height: 500,
		});
	});

	test.each([
		[["crew", "--type", "Name"], 'wants "Field=text"'],
		[["crew", "--state", "sad"], "there are: happy"],
		[["crew", "--size", "big"], "like 1280x800"],
		[["crew", "changes"], "one scene at a time"],
	])("%p is refused with what to type instead", (args, why) => {
		expect(() => plan(args)).toThrow(why);
	});
});

describe("the control that is meant", () => {
	test("the whole name wins over a longer one that contains it", () => {
		expect(pick(["Recruit all", "Recruit"], "Recruit", "button")).toBe(1);
	});

	test("a part of the name is enough when one has it", () => {
		expect(pick(["Cancel", "New crewmate"], "crewmate", "button")).toBe(1);
	});

	test("two alike are refused, and #2 is the second", () => {
		expect(() => pick(["Edit", "Edit"], "Edit", "button")).toThrow('2 buttons match "Edit"');
		expect(pick(["Edit", "Cancel", "Edit"], "Edit#2", "button")).toBe(2);
	});

	test("a number in the name is the name", () => {
		expect(pick(["Open #1", "Open #12"], "Open #12", "button")).toBe(1);
	});
});

describe("the steps", () => {
	test("open a form, fill it, send it and wait for the answer", async () => {
		screen();
		const { steps } = plan([
			"crew",
			"--click",
			"New",
			"--type",
			"Name=Nami",
			"--click",
			"Recruit",
			"--wait",
			"Nami is on the crew",
		]);
		expect(await walk(tab, steps)).toBeUndefined();
	});

	test("one that cannot be done stops the rest and says what is there", async () => {
		screen();
		const { steps } = plan(["crew", "--click", "Hire", "--click", "New"]);
		expect(await walk(tab, steps)).toBe(
			'--click "Hire": no button named "Hire"; on screen: "New crewmate", "Recruit all"',
		);
		expect(document.querySelector("input")).toBeNull();
	});

	test("a disabled button is said to be disabled, not pressed", async () => {
		screen();
		expect(await walk(tab, plan(["crew", "--click", "Recruit all"]).steps)).toContain(
			'"Recruit all" is disabled',
		);
	});

	test("a text that never comes ends the wait", async () => {
		screen();
		expect(await walk(tab, plan(["crew", "--wait", "Nobody"]).steps, 80)).toContain(
			'"Nobody" did not appear',
		);
	});
});
