// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";

// Regression (1.5.0-alpha.31, crew team screens): `var(--ca-text-muted)` is no token of the kit, so every hint in the
// invite dialog and the join sheet fell back to the inherited colour and read as strong as the body text; the same
// held for `--ca-border-subtle` (a `border:` shorthand with an invalid value is dropped whole: cards with no edge),
// `--ca-accent`, `--ca-text-on-brand`, … A custom property that nobody defines costs nothing at build time, so this
// reads what the kit and the app define and what each stylesheet and component asks for.

const SRC = join(import.meta.dir, "..");
const KIT = join(import.meta.dir, "../../node_modules/@codeatlasdev/ui/dist");

function files(dir: string, ext: RegExp, out: string[] = []): string[] {
	for (const name of readdirSync(dir)) {
		const p = join(dir, name);
		if (statSync(p).isDirectory()) files(p, ext, out);
		else if (ext.test(name)) out.push(p);
	}
	return out;
}

function defined(): Set<string> {
	const set = new Set<string>();
	for (const f of [...files(KIT, /\.(css|js|svelte)$/), ...files(SRC, /\.(css|svelte|ts)$/)]) {
		for (const m of readFileSync(f, "utf8").matchAll(/(--ca-[a-z0-9-]+)\s*:/g)) set.add(m[1]);
	}
	return set;
}

/** Files another change owns until it lands (#1360): their tokens are fixed in that change, not here. */
const WAITING = ["lib/crew/workspace/CrewSidebar.svelte", "lib/crew/profile/CrewmateProfile.svelte"];

test("every kit token a crew screen reads without a fallback exists", () => {
	const known = defined();
	const missing: string[] = [];
	for (const f of files(join(SRC, "lib"), /\.(css|svelte)$/)) {
		const rel = relative(SRC, f);
		if (WAITING.includes(rel)) continue;
		// A token read as the fallback of another (`var(--ob-accent, var(--ca-accent))`) is a chain someone chose.
		for (const m of readFileSync(f, "utf8").matchAll(/(?<!var\(--[a-z0-9-]+,\s?)var\((--ca-[a-z0-9-]+)\)/g)) {
			if (!known.has(m[1])) missing.push(`${rel}: ${m[1]}`);
		}
	}
	expect([...new Set(missing)].sort()).toEqual([]);
});
