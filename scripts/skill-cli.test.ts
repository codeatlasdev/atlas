// The atlas skill names only commands and flags that exist (#1585): checked against `testdata/cli-tree.json`, which the
// CLI's own test writes from its argument parser.
import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dir, "..");

interface Node {
	name: string;
	flags: string[];
	subcommands: Node[];
}

/** Each `atlas …` written as code: inline or in a fence, up to `--`, a pipe or a comment. */
export function invocations(markdown: string): string[][] {
	const code: string[] = [];
	for (const [, fence, inline] of markdown.matchAll(/```[a-z]*\n([\s\S]*?)```|`([^`\n]+)`/g)) code.push(...(fence ?? inline)!.split("\n"));
	// A comment in a fenced example is prose.
	return code.flatMap((line) =>
		[...line.split("#")[0]!.matchAll(/(?<![\w./-])atlas +([^#|;&`]*)/g)].map(([, rest]) => rest!.split(/ -- | --$/)[0]!.trim().split(/\s+/)),
	);
}

/** Commands `--help` does not list, which text may still name. */
const HIDDEN = ["hostd", "hook", "mcp", "install", "uninstall", "version", "link", "unlink", "skills"];

/** What is wrong with one invocation; `undefined` when every command and flag in it exists. */
export function problem(tree: Node[], words: string[]): string | undefined {
	const shown = `atlas ${words.join(" ")}`;
	if (HIDDEN.includes(words[0]!)) return undefined;
	let node: Node | undefined;
	let nodes = tree;
	for (const word of words) {
		const clean = word.replace(/^\[|[\]…,.:)]+$/g, "");
		if (clean.startsWith("-")) {
			const flag = clean.split("=")[0]!;
			if (flag.startsWith("--") && flag !== "--help" && flag !== "--version" && !node?.flags.includes(flag)) return `${shown}: no flag ${flag}`;
			continue;
		}
		const next = nodes.find((n) => n.name === clean);
		if (next) [node, nodes] = [next, next.subcommands];
		// The first word must be a command (or a path); after a command, anything else is its argument.
		else if (!node) return /^[<./]/.test(clean) || clean === "help" ? undefined : `${shown}: no command ${clean}`;
	}
	return undefined;
}

describe("skills/atlas", () => {
	const tree = JSON.parse(readFileSync(join(root, "testdata/cli-tree.json"), "utf8")) as Node[];

	test("an unknown command and an unknown flag are found", () => {
		const fake: Node[] = [{ name: "wt", flags: [], subcommands: [{ name: "new", flags: ["--from"], subcommands: [] }] }];
		const found = invocations("Run `atlas wt new x --from main`, `atlas nope` and `atlas wt new --nope`.").map((w) => problem(fake, w));
		expect(found).toEqual([undefined, "atlas nope: no command nope", "atlas wt new --nope: no flag --nope"]);
	});

	test("names only commands and flags that exist", () => {
		const dir = join(root, "skills/atlas");
		const wrong = readdirSync(dir)
			.filter((f) => f.endsWith(".md"))
			.flatMap((f) => invocations(readFileSync(join(dir, f), "utf8")).map((w) => problem(tree, w)))
			.filter(Boolean);
		expect(wrong).toEqual([]);
	});
});
