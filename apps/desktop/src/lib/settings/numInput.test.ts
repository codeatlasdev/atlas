// @ts-nocheck bun test runtime types are not part of the app tsconfig
// A number with a unit kept its value hidden: the unit sat inside a box of fixed width (#1533). No layout runs here, so
// this holds the box to growing with the unit; the fit itself is measured in the gallery.
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import { flushSync, mount, unmount } from "svelte";

// The kit is mocked by other suites of the same process: take the real component before NumInput imports it.
await (await import("../../../test/uiKit.ts")).useRealKit("TextField");
const { default: NumInput } = await import("./NumInput.svelte");

for (const unit of ["lines", "linhas", "MB"])
	test(`the box grows by the ${unit.length} characters of "${unit}" and shows the whole value`, () => {
		const saved = [];
		const app = mount(NumInput, {
			target: document.body,
			props: { label: "scrollback", unit, value: 10000, onchange: (v) => saved.push(v) },
		});
		flushSync();
		const input = document.querySelector("input");
		expect(input.value).toBe("10000");
		expect(document.querySelector(".ca-tf").textContent).toContain(unit);
		expect(document.querySelector(".ca-tf").getAttribute("style")).toContain(`calc(72px + ${unit.length}ch)`);
		input.value = " 64 ";
		input.dispatchEvent(new Event("change", { bubbles: true }));
		expect(saved).toEqual([64]);
		unmount(app);
		document.body.innerHTML = "";
	});
