import { describe, expect, test } from "bun:test";
import { fieldHits } from "./fields.ts";

const hits = (source: string) => fieldHits("apps/desktop/src/lib/x.svelte", source).map((h) => `${h.line} ${h.message.split(":")[0]}`);
const UNBOXED = "a raw text field without the app's field box";
const PAINTS = "a text field paints its own border, fill or radius";

describe("raw-field rule", () => {
	test("a raw input or textarea with its own look is a hit, a file picker or a checkbox is not", () => {
		expect(
			hits('<input class="q" />\n<textarea></textarea>\n<input type="file" /><input type="checkbox" />\n<style>\n\t.q { border: 1px solid red; }\n</style>\n'),
		).toEqual([`1 ${UNBOXED}`, `2 ${UNBOXED}`]);
	});

	test("the field box on the control: sizing is free, border, fill and radius are not", () => {
		const boxed = '<input class="atlas-field q" />\n<style>\n\t.q {\n\t\twidth: 80px;\n\t\tborder-radius: var(--ca-radius-lg);\n\t}\n';
		expect(hits(`${boxed}</style>`)).toEqual([]);
		expect(hits(`${boxed}\t.q:focus { border-color: red; }\n\t.q { border-radius: 4px; background: #000; }\n</style>`)).toEqual([
			`7 ${PAINTS}`,
			`8 ${PAINTS}`,
			`8 ${PAINTS}`,
		]);
	});

	test("in a box around it the control only takes its browser look away, and the box does not repaint itself", () => {
		const markup = '<label class="atlas-field search"><input /></label>\n<style>\n';
		expect(hits(`${markup}\t.search input { border: 0; background: none; }\n</style>`)).toEqual([]);
		expect(hits(`${markup}\t.search { background: red; }\n\tinput { border: 1px solid; }\n</style>`)).toEqual([`3 ${PAINTS}`, `4 ${PAINTS}`]);
	});
});
