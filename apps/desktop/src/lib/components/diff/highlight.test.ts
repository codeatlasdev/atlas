// @ts-nocheck bun test runtime types are not part of the app tsconfig
// Highlighting one huge hunk parsed all of it in one go (1.7 s for 400,000 lines): the page froze behind it. The other
// shape of the same freeze is thousands of small hunks (a mass rename, a lock file): all parsed with no task in between,
// and each one handed over on its own, which copies the whole record and redraws the rows every time.
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { highlightFiles, SLICE } from "./highlight.ts";

const hunk = (n: number) => ({
	header: "@@",
	old_start: 1,
	new_start: 1,
	lines: Array.from({ length: n }, (_, i) => ({ kind: "add", new_no: i + 1, text: `const v${i} = "${i}";` })),
});
const file = (path: string, hunks: number, lines: number) => ({
	path,
	status: "modified",
	binary: false,
	staged: false,
	hunks: Array.from({ length: hunks }, () => hunk(lines)),
});

/** Highlight `files`, counting the hand-overs (one record copy and redraw each) and the page's turns meanwhile. */
async function run(files, alive?: () => boolean) {
	let turns = 0;
	let done = false;
	const turn = () => !done && (turns++, setTimeout(turn, 0));
	setTimeout(turn, 0);
	const got: Record<string, string[]> = {};
	let updates = 0;
	await highlightFiles(files, (batch) => (updates++, Object.assign(got, batch)), alive);
	done = true;
	return { got, updates, turns };
}

test("a long hunk is highlighted in slices, with the page's tasks running in between", async () => {
	const { got, turns } = await run([file("a.ts", 1, SLICE * 5)]);
	expect(turns).toBeGreaterThanOrEqual(4);
	const html = got["a.ts#0"];
	expect(html).toHaveLength(SLICE * 5);
	expect(html[SLICE * 4 + 7]).toContain("<span");
});

test.each([
	["5,000 hunks in one file", [file("lock.ts", 5000, 3)], 5000],
	["2,000 files with one hunk each", Array.from({ length: 2000 }, (_, i) => file(`m${i}.ts`, 1, 3)), 2000],
])("%s: handed over in batches, with turns in between", async (_name, files, hunks) => {
	const { got, updates, turns } = await run(files);
	expect(Object.keys(got)).toHaveLength(hunks);
	// A hunk costs at least 20 lines of budget, so a batch is at most SLICE / 20 hunks: tens of copies, not thousands.
	expect(updates).toBeLessThanOrEqual(Math.ceil((hunks * 20) / SLICE) + 1);
	expect(turns).toBeGreaterThanOrEqual(updates - 1);
	expect(updates).toBeGreaterThan(1);
});

test("a diff that was replaced meanwhile stops being highlighted", async () => {
	const { updates } = await run([file("a.ts", 1, SLICE * 5)], () => false);
	expect(updates).toBe(0);
});
