// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import { inLocale } from "../../../../test/locale.ts";
import { approvalHeadline } from "./approvalHeadline.ts";

const bash = (command: string) => approvalHeadline("Bash", { command });

describe("approvalHeadline: Bash, one recognised call said in plain words", () => {
	test("git push <remote> <branch>", () => {
		expect(bash("git push origin feat/crew-cards")).toBe("Push branch feat/crew-cards to origin");
		expect(bash("git push -u origin main")).toBe("Push branch main to origin");
		expect(bash("git push 'origin' \"my-branch\"")).toBe("Push branch my-branch to origin");
	});

	test("a push that does more than push a branch says nothing (the raw command is the card)", () => {
		expect(bash("git push --force origin main")).toBeNull();
		expect(bash("git push -f origin main")).toBeNull();
		expect(bash("git push origin +main")).toBeNull();
		expect(bash("git push origin HEAD:refs/heads/prod")).toBeNull();
		expect(bash("git push origin :main")).toBeNull();
		expect(bash("git push origin --delete main")).toBeNull();
		expect(bash("git push origin")).toBeNull();
		expect(bash("git push")).toBeNull();
	});

	test("gh pr create names the repo and the title when they are given", () => {
		expect(bash("gh pr create")).toBe("Open a pull request");
		expect(bash("gh pr create --fill --draft")).toBe("Open a pull request");
		expect(bash('gh pr create --title "Fix the flaky test" --body "why"')).toBe(
			"Open a pull request: Fix the flaky test",
		);
		expect(bash("gh pr create -R codeatlasdev/atlas")).toBe("Open a pull request on codeatlasdev/atlas");
		expect(bash("gh pr create --repo=codeatlasdev/atlas -t 'Fix it'")).toBe(
			"Open a pull request on codeatlasdev/atlas: Fix it",
		);
		expect(bash("gh pr create --web")).toBeNull();
	});

	test("gh pr merge names the number, only with the flags that change nothing else", () => {
		expect(bash("gh pr merge 1274")).toBe("Merge pull request #1274");
		expect(bash("gh pr merge 12 --squash --delete-branch")).toBe("Merge pull request #12");
		// `#12` is a shell comment: nothing would merge.
		expect(bash("gh pr merge #12")).toBeNull();
		expect(bash("gh pr merge 12 --admin")).toBeNull();
		expect(bash("gh pr merge")).toBeNull();
		expect(bash("gh pr merge my-branch")).toBeNull();
	});

	test("rm -r says what goes", () => {
		expect(bash("rm -rf build")).toBe("Delete build");
		expect(bash("rm -r ./target/debug")).toBe("Delete ./target/debug");
		expect(bash("rm -fr 'my dir'")).toBe("Delete my dir");
		expect(bash("rm -rf a b c")).toBe("Delete a and 2 more");
		expect(bash("rm file.txt")).toBeNull();
		expect(bash("rm -rf")).toBeNull();
		expect(bash("rm -rf --no-preserve-root /")).toBeNull();
	});

	test("anything that is not one plain call is not described", () => {
		expect(bash("git push origin main && rm -rf /")).toBeNull();
		expect(bash("cd x && git push origin main")).toBeNull();
		expect(bash("git push origin main; ls")).toBeNull();
		expect(bash("git push origin main | tee log")).toBeNull();
		expect(bash("git push origin $(whoami)")).toBeNull();
		expect(bash("rm -rf `pwd`")).toBeNull();
		expect(bash("rm -rf *")).toBeNull();
		expect(bash("rm -rf ~")).toBeNull();
		expect(bash('rm -rf "$HOME"')).toBeNull();
		expect(bash("git push origin main\nrm -rf /")).toBeNull();
		expect(bash("git push origin 'main")).toBeNull();
		expect(bash("FOO=1 git push origin main")).toBeNull();
		expect(bash("ls -la")).toBeNull();
		expect(bash("")).toBeNull();
	});

	test("a Bash call without a command string is not described", () => {
		expect(approvalHeadline("Bash", {})).toBeNull();
		expect(approvalHeadline("Bash", { command: 3 })).toBeNull();
		expect(approvalHeadline("Bash", null)).toBeNull();
	});
});

describe("approvalHeadline: files and MCP tools", () => {
	test("Edit and MultiEdit change a path; Write says it may overwrite", () => {
		expect(approvalHeadline("Edit", { file_path: "src/a.ts", old_string: "x", new_string: "y" })).toBe(
			"Change src/a.ts",
		);
		expect(approvalHeadline("MultiEdit", { file_path: "src/a.ts", edits: [] })).toBe("Change src/a.ts");
		expect(approvalHeadline("Write", { file_path: "src/new.ts", content: "" })).toBe(
			"Create or overwrite src/new.ts",
		);
	});

	test("no path, no headline; invisible characters in a path are written as escapes", () => {
		expect(approvalHeadline("Edit", { old_string: "x" })).toBeNull();
		expect(approvalHeadline("Write", { file_path: "" })).toBeNull();
		expect(approvalHeadline("Edit", { file_path: "a\nPush branch main to origin" })).not.toContain("\n");
	});

	test("an MCP tool reads server: tool", () => {
		expect(approvalHeadline("mcp__db__query", { sql: "select 1" })).toBe("db: query");
		expect(approvalHeadline("mcp__claude_ai_Gmail__search_threads", {})).toBe(
			"claude_ai_Gmail: search_threads",
		);
		expect(approvalHeadline("mcp__db", {})).toBeNull();
		expect(approvalHeadline("mcp____query", {})).toBeNull();
	});

	test("an unknown tool has no headline: the card keeps 'Wants to run <tool>'", () => {
		expect(approvalHeadline("WebFetch", { url: "https://example.com" })).toBeNull();
		expect(approvalHeadline("Task", { prompt: "x" })).toBeNull();
	});
});

describe("approvalHeadline in pt-BR", () => {
	test("each wording is translated, what the person typed is not", async () => {
		await inLocale("pt-BR", () => {
			expect(bash("git push origin main")).toBe("Enviar a branch main para origin");
			expect(bash("gh pr create")).toBe("Abrir um pull request");
			expect(bash("gh pr create -R a/b -t 'Oi'")).toBe("Abrir um pull request em a/b: Oi");
			expect(bash("gh pr merge 7")).toBe("Fazer merge do pull request #7");
			expect(bash("rm -rf a b")).toBe("Excluir a e mais 1");
			expect(approvalHeadline("Edit", { file_path: "a.ts" })).toBe("Alterar a.ts");
			expect(approvalHeadline("Write", { file_path: "a.ts" })).toBe("Criar ou sobrescrever a.ts");
			expect(approvalHeadline("mcp__db__query", {})).toBe("db: query");
		});
	});
});
