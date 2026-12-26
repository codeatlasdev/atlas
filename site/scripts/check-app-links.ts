// bun scripts/check-app-links.ts   (after `bun run build`)
// The phone app links into the docs (apps/mobile/lib, AtlasLinks.docs(page, section)). The site sends a Brazilian to the pt-BR page
// of the same link, so every section has to exist, by its English id, in the built page of both languages.
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..", "..");
const app = join(root, "apps", "mobile", "lib");
const targets = new Map<string, [page: string, section: string]>();
for (const file of new Bun.Glob("**/*.dart").scanSync(app))
	for (const m of readFileSync(join(app, file), "utf8").matchAll(/\bdocs\(\s*'([\w/-]+)'\s*,\s*'([^']+)'/g)) targets.set(`${m[1]}#${m[2]}`, [m[1]!, m[2]!]);
if (targets.size === 0) throw new Error("no AtlasLinks.docs(page, section) found in apps/mobile/lib: did the helper change?");

const missing: string[] = [];
for (const [name, [page, section]] of targets)
	for (const prefix of ["", "pt-br/"]) {
		const path = join(import.meta.dir, "..", "dist", prefix, "docs", page, "index.html");
		if (!existsSync(path)) missing.push(`/${prefix}docs/${name}: the page was not built`);
		else if (!readFileSync(path, "utf8").includes(`id="${section}"`)) missing.push(`/${prefix}docs/${name}: no element has that id`);
	}
if (missing.length) {
	console.error(`✗ links of the phone app that land at the top of the page:\n  ${missing.join("\n  ")}`);
	process.exit(1);
}
console.log(`✓ ${targets.size} section links of the phone app exist in en and pt-BR`);
