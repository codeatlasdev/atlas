// A renamed or deleted script leaves callers that only fail when someone finally runs them (migration-e2e.ts kept
// calling two converted scripts). Every `scripts/…` file named by a script, package.json, a workflow, an action or
// atlas.yaml must exist: at the root, or as the tail of a tracked path (`cd apps/desktop && bun scripts/test.ts`).
import { expect, test } from "bun:test";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");

test("no script, package.json, workflow or atlas.yaml names a scripts/ file that does not exist", () => {
	const tracked = Bun.spawnSync(["git", "ls-files"], { cwd: root }).stdout.toString().split("\n").filter(Boolean);
	// Tests and fixtures name files they make up or that once existed.
	const callers = tracked.filter(
		(f) => /^(scripts\/|\.github\/.*\.ya?ml$|atlas\.yaml$)|(^|\/)package\.json$/.test(f) && !/\.test\.ts$|\/fixtures\//.test(f) && existsSync(join(root, f)),
	);
	const missing: string[] = [];
	for (const file of callers)
		for (const [ref] of readFileSync(join(root, file), "utf8").matchAll(/(?<![\w-])scripts\/[\w./-]*\w\.(?:sh|ts|py|mjs|js|ps1)\b/g))
			if (!existsSync(join(root, ref)) && !tracked.some((t) => t.endsWith(`/${ref}`) && existsSync(join(root, t)))) missing.push(`${file}: ${ref}`);
	expect(missing).toEqual([]);
});
