// @ts-nocheck bun test runtime types are not part of the app tsconfig
// The edge of every field (#1533) reads 3:1 at rest, under the pointer, in focus and in error, in every built-in theme
// and in imported editor themes: against each surface a field sits on and against the field's own fill. The edge is
// translucent, so it is measured as painted: over the fill (a border is drawn over its own element's background).
import { describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { contrast, over, parseHex } from "./color.ts";
import { FIELD_FILL, complete } from "./derive.ts";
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

const PAGE = ["background", "editor.background", "surface.background"];
const DIALOG = ["elevated_surface.background"];
const rgb = (c: string) => c.slice(0, 7);
/** `color` over `under` as the 8-bit screen paints it: alpha is a byte, and each premultiplied term rounds on its own. */
const painted = (color: string, under: string, alpha = parseHex(color).a) => {
	const a = Math.round(alpha * 255);
	const top = parseHex(color);
	const bottom = parseHex(under);
	const channel = (t: number, b: number) =>
		Math.min(255, Math.round((t * a) / 255) + Math.round((b * (255 - a)) / 255))
			.toString(16)
			.padStart(2, "0");
	return `#${channel(top.r, bottom.r)}${channel(top.g, bottom.g)}${channel(top.b, bottom.b)}`;
};
/** app.css `--ca-field-border-hover`: `color-mix(in srgb, edge, text 35%)`, which mixes premultiplied. */
const hover = (edge: string, text: string) => {
	const { a } = parseHex(edge);
	const alpha = 0.65 * a + 0.35;
	return `${over(rgb(text), rgb(edge), 0.35 / alpha)}${Math.round(alpha * 255)
		.toString(16)
		.padStart(2, "0")}`;
};

describe("the field edge is 3:1 in every state", () => {
	for (const t of [...builtIn, ...imported])
		test(`${t.name} (${t.appearance})`, () => {
			const s = complete(t.style, t.appearance);
			const fails: string[] = [];
			for (const [surfaces, soft] of [
				[PAGE, s["border.control_soft"]],
				[DIALOG, s["border.control_overlay"]],
			])
				for (const key of surfaces) {
					const surface = rgb(s[key]);
					const fill = painted(s.text, surface, FIELD_FILL);
					const states = {
						rest: soft,
						hover: hover(soft, s.text),
						focus: s["border.selected"],
						error: s.error,
						"more contrast": s["border.control"],
					};
					for (const [state, color] of Object.entries(states)) {
						const line = painted(color, fill);
						for (const [side, under] of [
							["outside", surface],
							["inside", fill],
						]) {
							const r = contrast(line, under);
							if (r < 3) fails.push(`${state} ${side} on ${key}: ${r.toFixed(2)}`);
						}
					}
					// The example in an empty field reads, and is weaker than a value.
					const example = over(rgb(s["text.muted"]), fill, 0.8);
					expect(contrast(example, fill)).toBeGreaterThanOrEqual(3);
					expect(contrast(example, fill)).toBeLessThan(contrast(rgb(s.text), fill));
				}
			// A switch, checkbox or radio (edge and off knob) is drawn with the strong colour, on a page or in a dialog.
			for (const key of [...PAGE, ...DIALOG]) {
				const r = contrast(rgb(s["border.control"]), rgb(s[key]));
				if (r < 3) fails.push(`switch, checkbox, radio on ${key}: ${r.toFixed(2)}`);
			}
			expect(fails).toEqual([]);
		});
});
