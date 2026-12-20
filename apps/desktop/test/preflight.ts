// @ts-nocheck bun test runtime types are not part of the app tsconfig
/**
 * First `bun test` preload: a checkout without `bun install` has no `node_modules`, and every test file then dies on
 * the import of `@inlang/paraglide-js` in `setup.ts`, which reads as 67 unrelated failures; one without `bun run icons`
 * has no `src/lib/icon-data/icons.json` (generated, not committed) and every file that reaches `icons.ts` dies on it.
 * Say what to run instead.
 */
import { existsSync } from "node:fs";
import { join } from "node:path";
import { preflightProblem } from "../scripts/testWorkers.ts";

const problem = preflightProblem((rel) => existsSync(join(import.meta.dir, "..", rel)));
if (problem) throw new Error(problem);
