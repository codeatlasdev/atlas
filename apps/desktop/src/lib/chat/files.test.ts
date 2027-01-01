// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { chips, cutFiles, pastedPaths, titleOf, withFiles } from "./files.ts";

const SHOT = "/Users/ana/Downloads/CleanShot 2026-12-31 at 18.38.30@2x.png";

describe("files of a message", () => {
	test("come back apart from the words, whatever their names", () => {
		const files = [
			SHOT,
			"/a/b.ts",
			"C:\\Users\\Ana Lu\\x.pdf",
			'/a/say "hi".md',
			"/a/it's.md",
			"\\\\nas\\share\\x.txt",
		];
		for (const text of ["look at this", "two\n\nparagraphs", "", "ends with @src/cart.ts"])
			expect(cutFiles(withFiles(text, files))).toEqual({ text, files });
	});

	test("words with no file keep every character, also what is still being typed", () => {
		for (const text of [
			"hello ",
			"a\n\n",
			"@",
			"@src/cart.ts",
			"mail me @ana",
			"@changes",
			"see @/etc/hosts now",
		])
			expect(cutFiles(text)).toEqual({ text, files: [] });
		expect(withFiles("hello ", [])).toBe("hello ");
	});

	test("two of one name say their folder, one alone does not", () => {
		expect(chips(["/a/cart/index.ts", "/a/user/index.ts", "/a/x.ts"])).toEqual([
			{ path: "/a/cart/index.ts", name: "index.ts", folder: "cart" },
			{ path: "/a/user/index.ts", name: "index.ts", folder: "user" },
			{ path: "/a/x.ts", name: "x.ts" },
		]);
	});

	test("a title is the words, and a file's name only when there are none; never a path", () => {
		expect(titleOf(withFiles("Fix the cart\nplease", [SHOT]))).toBe("Fix the cart");
		expect(titleOf(withFiles("", ["/a/b/notes.pdf"]))).toBe("notes.pdf");
	});
});

describe("pasted paths", () => {
	test("as a terminal, a file manager and a browser write them", () => {
		expect(pastedPaths("/Users/ana/My\\ File.pdf")).toEqual(["/Users/ana/My File.pdf"]);
		expect(pastedPaths(`'${SHOT}'\n`)).toEqual([SHOT]);
		expect(pastedPaths("file:///Users/ana/My%20File.pdf")).toEqual(["/Users/ana/My File.pdf"]);
		expect(pastedPaths("file:///C:/Users/x.pdf")).toEqual(["C:/Users/x.pdf"]);
		expect(pastedPaths("C:\\Users\\Ana Lu\\x.pdf")).toEqual(["C:\\Users\\Ana Lu\\x.pdf"]);
		expect(pastedPaths("/a/b\n/a/c")).toEqual(["/a/b", "/a/c"]);
	});

	test("a command, a sentence and a list with something else in it are words", () => {
		for (const text of [
			"/compact",
			"",
			"hello",
			"src/cart.ts",
			"/a/b\nand this",
			"https://a.b/c",
			"file://%zz/a",
		])
			expect(pastedPaths(text)).toEqual([]);
	});
});
