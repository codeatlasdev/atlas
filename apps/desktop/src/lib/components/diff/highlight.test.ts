// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Highlighting one huge hunk parsed all of it in one go (1.7 s for 400,000 lines): the page froze behind it.
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { highlightFile, SLICE } from "./highlight.ts";

const hunk = (n: number) => ({
	header: "@@",
	old_start: 1,
	new_start: 1,
	lines: Array.from({ length: n }, (_, i) => ({ kind: "add", new_no: i + 1, text: `const v${i} = "${i}";` })),
});
const file = (n: number) => ({
	path: "a.ts",
	status: "modified",
	binary: false,
	staged: false,
	hunks: [hunk(n)],
});

test("a long hunk is highlighted in slices, with the page's tasks running in between", async () => {
	let turns = 0;
	let done = false;
	const turn = () => !done && (turns++, setTimeout(turn, 0));
	setTimeout(turn, 0);
	const got: Record<string, string[]> = {};
	await highlightFile(file(SLICE * 5), (k, html) => (got[k] = html));
	done = true;
	expect(turns).toBeGreaterThanOrEqual(4);
	const html = got["a.ts#0"];
	expect(html).toHaveLength(SLICE * 5);
	expect(html[SLICE * 4 + 7]).toContain("<span");
	expect(html[SLICE * 4 + 7].replace(/<[^>]+>/g, "")).toBe(
		`const v${SLICE * 4 + 7} = &quot;${SLICE * 4 + 7}&quot;;`,
	);
});

test("a diff that was replaced meanwhile stops being highlighted", async () => {
	const got: string[] = [];
	await highlightFile(
		file(SLICE * 5),
		(k) => got.push(k),
		() => false,
	);
	expect(got).toEqual([]);
});
