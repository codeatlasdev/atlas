// @ts-nocheck bun test runtime types are not part of the app tsconfig
// At rest a field is a soft fill with a hairline (app.css). What says something by its edge alone reads 3:1, in every
// built-in theme and in imported editor themes, against the surface and against a field's own fill: the focus, an error,
// a switch, and every field when the system asks for more contrast.
import { describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { contrast, over } from "./color.ts";
import { complete } from "./derive.ts";
import { parseVscodeTheme } from "./import/vscode.ts";
import { parseFamily } from "./schema.ts";

const builtIn = readdirSync(new URL("../themes", import.meta.url))
	.filter((f) => f.endsWith(".json"))
	.flatMap((f) => parseFamily(require(`../themes/${f}`)).themes);

// Editor themes whose own borders are faint or equal to the background: what an import most often brings.
const imported = [
	["Monokai", "dark", "#272822", "#f8f8f2", "#1e1f1c"],
	["Solarized Light", "light", "#fdf6e3", "#586e75", "#eee8d5"],
	["low contrast dark", "dark", "#2b2b2b", "#777777", "#2b2b2b"],
	["low contrast light", "light", "#ffffff", "#999999", "#f5f5f5"],
].map(([name, type, background, foreground, side]) =>
	parseVscodeTheme(
		JSON.stringify({
			name,
			type,
			colors: {
				"editor.background": background,
				"editor.foreground": foreground,
				"sideBar.background": side,
				"input.border": background,
			},
			tokenColors: [],
		}),
	),
);

const SURFACES = ["background", "editor.background", "surface.background", "elevated_surface.background"];
/** app.css `--ca-field-bg`: the text colour's share of a field's fill. */
const FIELD_FILL = 0.04;
/** app.css `::placeholder`: its opacity over the muted text colour. */
const EXAMPLE = 0.88;
const rgb = (c: string) => c.slice(0, 7);
describe("an edge that means something is 3:1", () => {
	for (const t of [...builtIn, ...imported])
		test(`${t.name} (${t.appearance})`, () => {
			const s = complete(t.style, t.appearance);
			const fails: string[] = [];
			for (const key of SURFACES) {
				const surface = rgb(s[key]);
				const fill = over(rgb(s.text), surface, FIELD_FILL);
				const states = {
					focus: s["border.selected"],
					error: s.error,
					"more contrast, switch, checkbox, radio": s["border.control"],
				};
				for (const [state, color] of Object.entries(states))
					for (const [side, under] of [
						["outside", surface],
						["inside", fill],
					]) {
						const r = contrast(rgb(color), under);
						if (r < 3) fails.push(`${state} ${side} on ${key}: ${r.toFixed(2)}`);
					}
				// The example in an empty field reads, and is weaker than a value.
				const example = over(rgb(s["text.muted"]), fill, EXAMPLE);
				expect(contrast(example, fill), key).toBeGreaterThanOrEqual(
					t.name.startsWith("low contrast") ? 3 : 4.5,
				);
				expect(contrast(example, fill)).toBeLessThan(contrast(rgb(s.text), fill));
			}
			expect(fails).toEqual([]);
		});
});
