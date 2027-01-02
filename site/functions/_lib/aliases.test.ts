import { expect, test } from "bun:test";
import { existsSync } from "node:fs";
import { ALIASED_PAGES, aliasOf } from "./aliases";

test("a guessed docs address leads to its page, in the same language and form", () => {
	expect(aliasOf("/docs/install/")).toBe("/docs/installation/");
	expect(aliasOf("/docs/proxy")).toBe("/docs/local-urls/");
	expect(aliasOf("/docs/config.md")).toBe("/docs/configuration.md");
	expect(aliasOf("/docs/atlas.yaml")).toBe("/docs/atlas-yaml/");
	expect(aliasOf("/pt-br/docs/ports/")).toBe("/pt-br/docs/local-urls/");
});

test("a real page, a file and an unknown address are left alone", () => {
	for (const p of ["/docs/", "/docs/cli/", "/docs/mcp.md", "/docs/constructor/", "/install.sh", "/docs/a/install/"]) expect(aliasOf(p)).toBeNull();
});

test("every alias leads to a docs page that exists", () => {
	for (const p of ALIASED_PAGES) expect(existsSync(`${import.meta.dir}/../../../docs/${p}.md`), p).toBe(true);
});
