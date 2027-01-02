import { expect, test } from "bun:test";
import { afterLeaving } from "./page-log.ts";

// Incident (run 53221651036): the menu sweep reloaded a page that was still loading a tab, and failed the next control for
// "undefined is not an object (evaluating 'C(t).default')", which that page said as it went away.
test("only what a page said after the script left it is set aside", () => {
	const left = [{ page: 1798848000000, age: 3300 }];
	const said = (page: number, age: number) => `[page ${page} +${age}ms] [atlas] unhandled route error: TypeError: x`;
	expect(afterLeaving(said(1798848000000, 3308), left)).toBe(true);
	expect(afterLeaving(said(1798848000000, 3299), left)).toBe(false);
	expect(afterLeaving(said(1798848009999, 3308), left)).toBe(false);
	expect(afterLeaving("an error with no page", left)).toBe(false);
});
