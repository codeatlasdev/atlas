// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";

// A path is clipped at its START (the file name stays visible) with `direction: rtl` on the clipping box. Two things
// broke on screen: in a bare RTL paragraph the bidi algorithm moves edge punctuation (`.logs/` read `/logs.`,
// incident #29), and with the text in a child isolate WebKit drew the ellipsis over the path or left a hole after it.
// The text is therefore the box's own text, and the box embeds it left-to-right with generated characters.
const { flushSync, mount, unmount } = await import("svelte");
const { default: PathText } = await import("./PathText.svelte");

function render(path: string) {
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(PathText, { target, props: { path } }));
	return { target, done: () => (unmount(app), target.remove()) };
}

// The paths that garble: edge punctuation, a trailing slash, a lone dotfile, an absolute path, `~`, and Hebrew/Arabic
// names (an isolate must keep them whole instead of re-ordering the surrounding path).
const PATHS = [
	".logs/",
	".logs/api.log",
	".env",
	"/usr/local/bin/",
	"~/Projects/atlas",
	"src/(group)/[id]/+page.svelte",
	"docs/שלום.md",
];

test.each(PATHS)("%p is the box's own text, embedded left to right", (p) => {
	const { target, done } = render(p);
	const box = target.querySelector(".path");
	expect(box.getAttribute("dir")).toBe("rtl");
	// What is copied is the path and nothing else; no child element for WebKit to truncate around.
	expect(box.textContent).toBe(p);
	expect(box.children).toHaveLength(0);
	done();
});

test("the embedding characters come from the stylesheet", async () => {
	const css = await Bun.file(new URL("./PathText.svelte", import.meta.url)).text();
	expect(css).toContain('content: "\\202A"');
	expect(css).toContain('content: "\\202C"');
});
