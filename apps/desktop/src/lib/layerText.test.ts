// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * Regression (#1531): the header's `white-space: nowrap` was inherited by the Notifications panel and its text ran
 * across the window. The cascade of layers and unlayered styles decides it, so a real engine is asked: WebKit, macOS.
 */
import { describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { inWebKit } from "../../test/webkit.ts";

const app = join(import.meta.dir, "../..");
const css = [
	join(app, "node_modules/@codeatlasdev/ui/dist/components/Popover/floating-layer.css"),
	join(app, "src/app.css"),
].map((f) => readFileSync(f, "utf8"));
const page = `<style>:root { --ca-text-primary: rgb(5, 5, 5); } ${css.join("\n")}
@layer ca.components { .ca-tooltip-content { color: rgb(1, 2, 3); font-size: 11px; font-weight: 700; } }</style>
<div style="white-space:nowrap;text-transform:uppercase;letter-spacing:2px;text-align:center;color:rgb(9,9,9)">
	<div id="popover" class="ca-floating">panel</div>
	<div id="native" popover>panel</div>
	<dialog id="dialog" open>panel</dialog>
	<div id="tooltip" class="ca-floating ca-tooltip-content">tip</div>
</div>`;

describe.skipIf(process.platform !== "darwin")("a layer declared inside a styled row", () => {
	test("starts from plain text, and keeps what it sets on purpose", async () => {
		const got = await inWebKit(
			page,
			`Object.fromEntries(["popover", "native", "dialog", "tooltip"].map((id) => {
				const s = getComputedStyle(document.getElementById(id));
				return [id, [s.whiteSpace, s.textTransform, s.letterSpacing, s.textAlign, s.color, s.fontSize, s.fontWeight]];
			}))`,
		);
		const plain = ["normal", "none", "normal", "start"];
		for (const id of ["popover", "native", "dialog"]) {
			expect(got[id].slice(0, 4)).toEqual(plain);
			expect(got[id][4]).toBe("rgb(5, 5, 5)");
		}
		// The size is app.css's one tooltip size; colour and weight stay what the layer set.
		expect(got.tooltip).toEqual([...plain, "rgb(1, 2, 3)", "12px", "700"]);
	}, 20_000); // Longer than the deadline of test/webkit.ts, whose error names the step.
});
