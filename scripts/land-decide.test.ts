import { describe, expect, test } from "bun:test";
import {
	type Entry,
	type PrFacts,
	MAX_RERUNS,
	englishOf,
	landable,
	nextAction,
	resolveSourceSha,
} from "./land-decide";

const green: PrFacts = {
	number: 1,
	state: "OPEN",
	isDraft: false,
	mergeable: "MERGEABLE",
	behindBy: 0,
	headSha: "aaa",
	checks: [
		{ name: "CI", bucket: "pass" },
		{ name: "Rust (ubuntu)", bucket: "pass" },
		{ name: "Signed-off-by", bucket: "pass" },
	],
};
const red = (name: string, bucket: "fail" | "cancel" = "fail"): PrFacts => ({
	...green,
	checks: [
		{ name: "CI", bucket: "fail" },
		{ name, bucket },
		{ name: "Signed-off-by", bucket: "pass" },
	],
});

describe("nextAction", () => {
	test.each<
		[string, PrFacts, Parameters<typeof nextAction>[1], number, ReturnType<typeof nextAction>["kind"]]
	>([
		["merged upstream", { ...green, state: "MERGED" }, null, 0, "done"],
		["closed", { ...green, state: "CLOSED" }, null, 0, "drop"],
		["draft", { ...green, isDraft: true }, null, 0, "skip"],
		// A stale head is updated before its checks count: green on an old base says nothing about what lands.
		["behind with green checks", { ...green, behindBy: 3 }, null, 0, "update"],
		["conflicting", { ...green, mergeable: "CONFLICTING" }, null, 0, "update"],
		[
			"mergeability unknown",
			{ ...green, mergeable: "UNKNOWN" },
			null,
			0,
			"wait",
		],
		["no checks yet", { ...green, checks: [] }, null, 0, "wait"],
		// Another workflow still running (the mobile rehearsals) holds the merge even when CI is green.
		[
			"one check pending",
			{
				...green,
				checks: [
					...green.checks,
					{ name: "Rehearsal (ios)", bucket: "pending" },
				],
			},
			null,
			0,
			"wait",
		],
		["all green", green, null, 0, "merge"],
		[
			"skipped checks are fine",
			{
				...green,
				checks: [...green.checks, { name: "Mobile", bucket: "skipping" }],
			},
			null,
			0,
			"merge",
		],
		[
			"real red",
			red("Rust (ubuntu)"),
			{ infra: [], real: ["Rust (ubuntu)"], cancelled: [] },
			0,
			"block",
		],
		[
			"lost runner",
			red("Rust (ubuntu)"),
			{ infra: ["Rust (ubuntu)"], real: [], cancelled: [] },
			0,
			"rerun",
		],
		[
			"cancelled CI job",
			red("Rust (ubuntu)", "cancel"),
			{ infra: [], real: [], cancelled: ["Rust (ubuntu)"] },
			1,
			"rerun",
		],
		[
			"lost runner, reruns spent",
			red("Rust (ubuntu)"),
			{ infra: ["Rust (ubuntu)"], real: [], cancelled: [] },
			MAX_RERUNS,
			"block",
		],
		// A red check from another workflow is not CI's to rerun, even when CI itself only lost a runner.
		[
			"red outside CI next to a lost runner",
			{
				...green,
				checks: [
					{ name: "Rust (ubuntu)", bucket: "fail" },
					{ name: "Rehearsal (ios)", bucket: "fail" },
				],
			},
			{ infra: ["Rust (ubuntu)"], real: [], cancelled: [] },
			0,
			"block",
		],
		["red with no CI run to read", red("Signed-off-by"), null, 0, "block"],
	])("%s → %s", (_name, f, ci, reruns, kind) => {
		expect(nextAction(f, ci, reruns).kind).toBe(kind);
	});

	test("a block names the failing job", () => {
		expect(
			nextAction(
				red("Rust (ubuntu)"),
				{ infra: [], real: ["Rust (ubuntu)"], cancelled: [] },
				0,
			).why,
		).toContain("Rust (ubuntu)");
	});
});

describe("landable", () => {
	const e = (pr: number, status: Entry["status"], head?: string): Entry => ({
		pr,
		status,
		head,
		reruns: 0,
		added: "",
	});

	test("queued and ready stay in order; blocked come back only when their head moved; merged and dropped never", () => {
		const entries = [
			e(1, "blocked", "x"),
			e(2, "queued"),
			e(3, "blocked", "y"),
			e(4, "merged"),
			e(5, "dropped"),
			e(6, "ready", "r"),
		];
		const heads = new Map([
			[1, "x"],
			[2, "b"],
			[3, "y2"],
			[6, "r"],
		]);
		expect(landable(entries, heads).map((x) => x.pr)).toEqual([2, 3, 6]);
	});
});

describe("resolveSourceSha", () => {
	const page = (body: string) =>
		`---\ntitle: Agentes\n${body}---\n\n# Agentes\n`;

	test("a conflict on the source_sha line only takes the merged English hash", () => {
		const text = page(
			"<<<<<<< HEAD\nsource_sha: 1111\n=======\nsource_sha: 2222\n>>>>>>> origin/main\n",
		);
		expect(resolveSourceSha(text, "abcd")).toBe(page("source_sha: abcd\n"));
	});

	test("two source_sha hunks in one file are both resolved", () => {
		const hunk =
			"<<<<<<< HEAD\nsource_sha: 11\n=======\nsource_sha: 22\n>>>>>>> main\n";
		expect(resolveSourceSha(`${hunk}text\n${hunk}`, "ff")).toBe(
			"source_sha: ff\ntext\nsource_sha: ff\n",
		);
	});

	// zdiff3/diff3 (a common global git setting) add the merge base between ours and theirs.
	test("a zdiff3 hunk with the base section is resolved the same way", () => {
		const text =
			"---\n<<<<<<< HEAD\nsource_sha: 22\n||||||| 9243a48\nsource_sha: 11\n=======\nsource_sha: 33\n>>>>>>> main\n---\n";
		expect(resolveSourceSha(text, "ff")).toBe("---\nsource_sha: ff\n---\n");
	});

	test("a quoted sha, the form docs/pt-BR pages use, stays quoted", () => {
		const text =
			'<<<<<<< HEAD\nsource_sha: "22"\n||||||| base\nsource_sha: "11"\n=======\nsource_sha: "33"\n>>>>>>> main\n';
		expect(resolveSourceSha(text, "ff")).toBe('source_sha: "ff"\n');
	});

	test("a CRLF checkout (Windows core.autocrlf) is resolved and keeps its CRLF line ends", () => {
		const text =
			'---\r\n<<<<<<< HEAD\r\nsource_sha: "22"\r\n||||||| base\r\nsource_sha: "11"\r\n=======\r\nsource_sha: "33"\r\n>>>>>>> main\r\n---\r\n';
		expect(resolveSourceSha(text, "ff")).toBe(
			'---\r\nsource_sha: "ff"\r\n---\r\n',
		);
	});

	test("a zdiff3 hunk whose base touches another line is left to a person", () => {
		const text =
			"<<<<<<< HEAD\nsource_sha: 22\n||||||| base\nsource_sha: 11\ntitle: A\n=======\nsource_sha: 33\n>>>>>>> main\n";
		expect(resolveSourceSha(text, "ff")).toBeNull();
	});

	test("any hunk touching another line is left to a person", () => {
		const text = page(
			"<<<<<<< HEAD\nsource_sha: 11\ntitle: A\n=======\nsource_sha: 22\ntitle: B\n>>>>>>> main\n",
		);
		expect(resolveSourceSha(text, "abcd")).toBeNull();
	});

	test("a file without conflict markers is not 'resolved'", () => {
		expect(resolveSourceSha(page("source_sha: 11\n"), "abcd")).toBeNull();
	});

	test("englishOf maps only pt-BR docs pages", () => {
		expect(englishOf("docs/pt-BR/mobile.md")).toBe("docs/mobile.md");
		expect(englishOf("docs/pt-BR/guide/a.md")).toBe("docs/guide/a.md");
		expect(englishOf("docs/mobile.md")).toBeNull();
		expect(englishOf("i18n/messages/pt-BR/x.json")).toBeNull();
	});
});
