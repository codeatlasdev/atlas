// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";

// Kit 4.2.0 (f889334): every backdrop blur comes from ONE place. Components no longer declare `backdrop-filter`; they set
// `data-ca-blur="<role>"` and `styles/surface.css` paints `var(--ca-blur-role)` from the tokens `html[data-style]` rewrites.
// The PR #34 rule still holds: the window is transparent and the pager translates content under floating surfaces, so a
// backdrop blur over swiped content re-renders every frame (tauri-apps/tauri#15471). Atlas runs `data-style="solid"`, where
// every tier resolves to `none`; the roles that read a LAYER token (`overlay`, `tooltip`, scrim) are the ones app.css zeroes.
// This reads the real kit CSS and Atlas's app.css, so a kit upgrade that adds a role, or a token Atlas stops zeroing, goes red.
const root = dirname(createRequire(import.meta.url).resolve("@codeatlasdev/ui/package.json"));
const surface = readFileSync(join(root, "dist/styles/surface.css"), "utf8");
const materials = readFileSync(join(root, "dist/styles/materials.css"), "utf8");
const app = readFileSync(new URL("../../app.css", import.meta.url), "utf8");

/** role -> the token its `[data-ca-blur="role"]` rule reads (`regular` shares a rule with the glass buttons, so it is named). */
const roles = Object.fromEntries([
	// Kit 5.0 groups a role with its `[data-ca-blur-layer]` twin in one selector list.
	...[
		...surface.matchAll(
			/\[data-ca-blur="([\w-]+)"\](?:,\s*\[data-ca-blur-layer="[\w-]+"\])?\s*\{\s*--ca-blur-role:\s*var\((--[\w-]+)\)/g,
		),
	].map((m) => [m[1], m[2]]),
	["regular", surface.match(/\.ca-icon-btn--glass\s*\{\s*--ca-blur-role:\s*var\((--[\w-]+)\)/)?.[1]],
]);

/**
 * Declarations of `--token: value` in every rule whose selector LIST contains `[data-style="<style>"]` (kit 4.6.0 groups
 * the opaque styles in one rule: `[data-style="solid"], :root:not([data-style]), …, [data-style="tonal"] { … }`). A later
 * rule of the same list wins, as in the cascade.
 */
function styleBlock(style: string) {
	const out: Record<string, string> = {};
	const flat = materials.replace(/\/\*[\s\S]*?\*\//g, "");
	for (const m of flat.matchAll(/([^{}]+)\{([^{}]*)\}/g))
		if (m[1].split(",").some((sel) => sel.trim() === `[data-style="${style}"]`))
			for (const d of m[2].matchAll(/(--[\w-]+):\s*([^;]+);/g)) out[d[1]] = d[2].trim();
	return out;
}
/** Atlas's unlayered `:root` declarations of blur tokens (they win over the kit's layers). */
const atlasRoot = Object.fromEntries(
	[...app.matchAll(/:root\s*\{([^}]*)\}/g)].flatMap((m) =>
		[...m[1].matchAll(/(--ca-[\w-]*blur):\s*([^;]+);/g)].map((d) => [d[1], d[2].trim()]),
	),
);
const solid = styleBlock("solid");
/** The `:root` indirections (`--ca-mat-thin-filter: var(--ca-blur-thin)`), which `data-style` does not rewrite. */
const base = Object.fromEntries(
	[...materials.matchAll(/(--ca-mat-[\w-]*filter):\s*(var\(--[\w-]+\));/g)].map((d) => [d[1], d[2]]),
);

/** The value a blur token has in Atlas: its own override, else what `data-style="solid"` sets, following `var()` links. */
function resolved(token: string): string | undefined {
	const v = atlasRoot[token] ?? solid[token] ?? base[token];
	const link = v?.match(/^var\((--[\w-]+)\)$/);
	return link ? resolved(link[1]) : v;
}

test("the kit's blur roles were found (guards the parse, not the blur)", () => {
	expect(Object.keys(roles)).toEqual(
		expect.arrayContaining([
			"ultra-thin",
			"thin",
			"thick",
			"chrome",
			"overlay",
			"tooltip",
			"chrome-layer",
			"sheet",
			"regular",
		]),
	);
});

test("under Atlas's tokens every kit blur role resolves to none (no blur over swiped content)", () => {
	// `regular` and `mat-*` read tier tokens that solid sets to none; every layer token is zeroed or solid.
	const blurred = Object.entries(roles)
		.map(([role, token]) => [role, token, resolved(token)])
		.filter(([, , v]) => v !== "none");
	expect(blurred).toEqual([]);
});

test("the layer tokens Atlas owns are zeroed in app.css, not left to the style's value", () => {
	for (const t of ["--ca-scrim-blur", "--ca-overlay-blur", "--ca-tooltip-blur", "--ca-sheet-blur"])
		expect(atlasRoot[t]).toBe("none");
});

test("the scrim is painted from --ca-scrim-blur (the one token a modal's ::backdrop reads)", () => {
	expect(surface).toMatch(/dialog\.ca-overlay::backdrop\s*\{[^}]*backdrop-filter:\s*var\(--ca-scrim-blur\)/);
});

// The one blur the roles do not cover: an explicit material ignores `data-style` (`.ca-surface[data-material="glass"]` is
// glass under every style), so a `Card material="glass"` over the pager blurs even though the app is solid.
test("no Atlas component asks the kit for an explicit glass/frosted/liquid material (it ignores data-style)", () => {
	const { readdirSync, statSync } = require("node:fs");
	const hits: string[] = [];
	const walk = (dir: string) => {
		for (const name of readdirSync(dir)) {
			const path = join(dir, name);
			if (statSync(path).isDirectory()) walk(path);
			else if (
				/\.svelte$/.test(name) &&
				/material=["'{](?:glass|frosted|liquid)/.test(readFileSync(path, "utf8"))
			)
				hits.push(path.replace(/.*\/src\//, "src/"));
		}
	};
	walk(Bun.fileURLToPath(new URL("../..", import.meta.url)));
	expect(hits).toEqual([]);
});

// Incident (space switch lag): the tests above model `data-style="solid"`, but nothing set it. `app.html`'s own
// pre-hydration script wrote `data-preset` and `data-ca-scheme` and never `data-style`, so `[data-style="solid"]` never
// matched at runtime and 25 chips inside the pager painted `blur(14px) saturate(1.65)`. Measured on the agent instance,
// 4 switches each: p95 frame gap 23-33 ms without it, 18-20 ms with it.
test("app.html selects the solid style before first paint (the style every blur test above assumes)", () => {
	const html = readFileSync(new URL("../../app.html", import.meta.url), "utf8");
	expect(html).toMatch(/setAttribute\(\s*["']data-style["']\s*,\s*["']solid["']\s*\)/);
});

test("the kit's solid recipe is the one that zeroes the tier blurs (so selecting it is what removes them)", () => {
	for (const t of [
		"--ca-blur-ultra-thin",
		"--ca-blur-thin",
		"--ca-blur-regular",
		"--ca-blur-thick",
		"--ca-blur-chrome",
	])
		expect(solid[t]).toBe("none");
});
