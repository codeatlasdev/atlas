// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { parseAttention } from "#lib/crew/attention.ts";
import { mergeable, mergeInOrder, parsePrs, watchOf, type MergeState } from "./prs.ts";

const raw = (n: number, extra: object = {}) => ({
	url: `https://github.com/o/r/pull/${n}`,
	repo: "o/r",
	number: n,
	head: `h${n}`,
	can_merge: true,
	...extra,
});

test("merge all presses each in order with the head shown, and one refusal does not stop the next", async () => {
	const prs = parsePrs([
		raw(1),
		raw(2, { blocker: { code: "checks_failed", detail: "test" } }),
		raw(3),
		raw(4, { can_merge: false }),
		raw(5),
	]);
	const sent: unknown[] = [];
	const seen: Record<string, MergeState[]> = {};
	const merged = await mergeInOrder(
		"box",
		mergeable(prs),
		(url, s) => (seen[url.slice(-1)] ??= []).push(s),
		async (_cmd, args) => {
			sent.push(args.prs);
			return {
				results: [
					(args.prs as { head: string }[])[0]!.head === "h3"
						? { outcome: "blocked", code: "moved" }
						: { outcome: "merged" },
				],
			};
		},
	);
	expect(merged).toBe(2);
	expect(sent).toEqual([1, 3, 5].map((n) => [{ url: `https://github.com/o/r/pull/${n}`, head: `h${n}` }]));
	expect(seen["3"]!.map((s) => s.state)).toEqual(["queued", "merging", "blocked"]);
	expect(seen["5"]!.at(-1)).toEqual({ state: "merged" });
});

test("a watch is found by repository and number, not by number alone", () => {
	const triggers = [
		{ kind: { type: "github", repo: "O/R", pr: 7 } },
		{ kind: { type: "github", repo: "o/other", pr: 8 } },
	];
	expect(watchOf(triggers, "o/r", 7)).toBe(triggers[0]!);
	expect(watchOf(triggers, "o/r", 8)).toBeUndefined();
});

// hostd's own serialization (`crew::tests::prs`, testdata/crew).
test("the merge_ready entry hostd sends reads as its pull requests, the failing one blocked", () => {
	const fixture = JSON.parse(
		readFileSync(
			join(import.meta.dir, "../../../../../../testdata/crew/crew_attention_merge_ready.json"),
			"utf8",
		),
	);
	const entry = parseAttention(fixture)![0]!;
	expect(entry.kind).toBe("merge_ready");
	expect(entry.ready).toBe(2);
	expect(mergeable(entry.prs!).map((p) => p.head)).toEqual(["a1", "c1"]);
	expect(entry.prs![1]!.blocker).toEqual({ code: "checks_failed", detail: "test" });
});

test("the watch hostd writes is found on its own pull request only", () => {
	const { triggers } = JSON.parse(
		readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crew_pr_watch.json"), "utf8"),
	);
	expect(watchOf(triggers, "o/r", 7)?.id).toBe("watch-1");
	expect(watchOf(triggers, "o/r", 8)).toBeUndefined();
});
