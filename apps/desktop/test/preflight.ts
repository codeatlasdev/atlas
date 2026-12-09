// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * First `bun test` preload: a checkout without `bun install` has no `node_modules`, and every test file then dies on
 * the import of `@inlang/paraglide-js` in `setup.ts`, which reads as 67 unrelated failures; one without `bun run icons`
 * has no `src/lib/icon-data/icons.json` (generated, not committed) and every file that reaches `icons.ts` dies on it.
 * Say what to run instead.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";

if (!existsSync(join(import.meta.dir, "../node_modules/@inlang/paraglide-js/package.json"))) {
	throw new Error(
		"apps/desktop has no usable node_modules: run `bun install --frozen-lockfile --cwd apps/desktop` (or `bun run desktop:test` from the repo root, which does it) and run the tests again.",
	);
}

if (!existsSync(join(import.meta.dir, "../src/lib/icon-data/icons.json"))) {
	throw new Error(
		"apps/desktop has no src/lib/icon-data/icons.json (generated, not committed): run `bun run --cwd apps/desktop icons` (or `bun run desktop:test` from the repo root, which does it) and run the tests again.",
	);
}
