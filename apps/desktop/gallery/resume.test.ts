// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pageKey, passedBefore, recordPass } from "./resume.ts";

function page() {
	const root = mkdtempSync(join(tmpdir(), "ui-resume-"));
	const [site, checker, out] = ["site", "checker", "out"].map((d) => join(root, d)) as [
		string,
		string,
		string,
	];
	mkdirSync(join(site, "assets"), { recursive: true });
	mkdirSync(checker);
	writeFileSync(join(site, "assets/app.js"), "one");
	writeFileSync(join(checker, "layout.ts"), "rule");
	return { site, checker, out, key: () => pageKey([site, checker]) };
}

test("a scene that passed is left out only while the page and the checker are the same bytes", () => {
	const p = page();
	recordPass(p.out, "tabs", p.key());
	expect(passedBefore(p.out, "tabs", p.key())).toBe(true);
	expect(passedBefore(p.out, "header", p.key())).toBe(false);

	writeFileSync(join(p.checker, "layout.ts"), "stricter rule");
	expect(passedBefore(p.out, "tabs", p.key())).toBe(false);
});

test("a file that only changes its name or moves its bytes to a neighbour changes the key", () => {
	const p = page();
	const before = p.key();
	writeFileSync(join(p.site, "assets/app.js"), "on");
	writeFileSync(join(p.site, "assets/b.js"), "e");
	const split = p.key();
	expect(split).not.toBe(before);
	writeFileSync(join(p.site, "assets/app.js"), "o");
	writeFileSync(join(p.site, "assets/b.js"), "ne");
	expect(p.key()).not.toBe(split);
});
