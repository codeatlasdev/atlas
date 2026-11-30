// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";

const strip = (s: string) => s.replace(/\/\*[\s\S]*?\*\//g, "");
const css = strip(readFileSync(new URL("../app.css", import.meta.url), "utf8"));
const html = readFileSync(new URL("../app.html", import.meta.url), "utf8");

// #289: Atlas turns GTK's overlay scrollbars off on Linux (a scroll made WebKitGTK composite at 60 Hz for four seconds).
// With overlay off GTK draws its own 21 px bar unless the element is styled with `::-webkit-scrollbar`, and WebKit only
// uses those rules while `scrollbar-width` AND `scrollbar-color` both compute to `auto` (measured on WebKitGTK 2.54.1:
// either one set alone gives 21 px, both `auto` gives the 6 px of the rules). macOS and Windows keep the standard
// properties for their own thin overlay bars, so the reset is for Linux only.
test("on Linux every element resets scrollbar-width and scrollbar-color to auto, so the 6 px ::-webkit-scrollbar rules draw", () => {
	const rule = css.match(/html\.linux\s+\*\s*\{([^}]*)\}/)?.[1] ?? "";
	expect(rule).toMatch(/scrollbar-width:\s*auto/);
	expect(rule).toMatch(/scrollbar-color:\s*auto/);
	expect(css).toMatch(/::-webkit-scrollbar\s*\{[^}]*width:\s*6px/);
});

test("the app's global thin scrollbar stays for the other platforms", () => {
	const star = css.match(/(?:^|\n)\*\s*\{([^}]*)\}/)?.[1] ?? "";
	expect(star).toMatch(/scrollbar-width:\s*thin/);
	expect(star).toMatch(/scrollbar-color:/);
});

test("app.html marks Linux (not macOS, not Windows) with the `linux` class before first paint", () => {
	expect(html).toMatch(/\/Mac\//);
	expect(html).toMatch(/classList\.add\("linux"\)/);
	const line = html.split("\n").find((l) => l.includes('classList.add("linux")')) ?? "";
	expect(line).toMatch(/!mac/);
	expect(line).toMatch(/Win/);
});
