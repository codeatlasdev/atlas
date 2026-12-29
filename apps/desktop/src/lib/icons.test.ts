// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { describe, expect, test } from "bun:test";
import { flushSync } from "svelte";
import { watch } from "../../test/watch.svelte.ts";
import { fileIcon, folderIcon, iconSet, iconsReady, resolveFile, resolveFolder } from "./icons.ts";

const m = {
	file: "file",
	folder: "folder",
	folderOpen: "folder-open",
	fileNames: { "package.json": "nodejs", dockerfile: "docker" },
	fileExtensions: { ts: "typescript", "test.ts": "typescript-test", "d.ts": "typescript-def", json: "json" },
	folderNames: { src: "folder-src" },
	folderNamesExpanded: { src: "folder-src-open" },
};

describe("resolveFile", () => {
	test("exact file name wins over the extension", () => {
		expect(resolveFile(m, "package.json")).toBe("nodejs");
	});
	test("longest dotted suffix wins", () => {
		expect(resolveFile(m, "foo.test.ts")).toBe("typescript-test");
		expect(resolveFile(m, "index.d.ts")).toBe("typescript-def");
	});
	test("falls back to the shorter suffix", () => {
		expect(resolveFile(m, "foo.bar.ts")).toBe("typescript");
	});
	test("is case-insensitive", () => {
		expect(resolveFile(m, "Dockerfile")).toBe("docker");
		expect(resolveFile(m, "INDEX.D.TS")).toBe("typescript-def");
	});
	test("unknown names and dotfiles get the default", () => {
		expect(resolveFile(m, "README")).toBe("file");
		expect(resolveFile(m, "a.unknown")).toBe("file");
		expect(resolveFile(m, ".hidden")).toBe("file");
	});
});

describe("resolveFolder", () => {
	test("closed and expanded use their own tables", () => {
		expect(resolveFolder(m, "src", false)).toBe("folder-src");
		expect(resolveFolder(m, "src", true)).toBe("folder-src-open");
	});
	test("is case-insensitive", () => {
		expect(resolveFolder(m, "SRC", false)).toBe("folder-src");
	});
	test("unknown folders fall back by state", () => {
		expect(resolveFolder(m, "whatever", false)).toBe("folder");
		expect(resolveFolder(m, "whatever", true)).toBe("folder-open");
	});
});

// The table is 1.3 MB of SVG and is not part of the first load: a tree drawn before it arrives must draw again when it does.
describe("the icon table arrives after startup", () => {
	test("a row drawn before it is empty and is drawn again with its icon", async () => {
		let arrive!: (d: unknown) => void;
		const icons = iconSet(() => new Promise((r) => (arrive = r)) as never);
		const drawn: string[] = [];
		const stop = watch(() => drawn.push(icons.file("a.ts")));
		expect(drawn).toEqual([""]);
		arrive({ ...m, svgs: { typescript: "<svg>ts</svg>" } });
		await icons.ready;
		flushSync();
		expect(drawn).toEqual(["", "<svg>ts</svg>"]);
		stop();
	});
});

describe("bundled manifest", () => {
	test("every resolved icon has an svg", async () => {
		await iconsReady;
		for (const f of ["a.ts", "index.d.ts", "package.json", "Cargo.toml", "noext"]) {
			expect(fileIcon(f)).toStartWith("<svg");
		}
		expect(folderIcon("src", true)).toStartWith("<svg");
		expect(folderIcon("nope", false)).toStartWith("<svg");
	});
});
