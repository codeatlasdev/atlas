// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { createHunkScroll } from "./hunkScroll.ts";

const scroller = () => {
	const el = document.createElement("div");
	document.body.append(el);
	return el;
};
const scrollTo = (el: HTMLElement, left: number) => {
	el.scrollLeft = left;
	el.dispatchEvent(new Event("scroll"));
};

test("the tables of one hunk scroll together, and another hunk stays where it was", () => {
	const scroll = createHunkScroll();
	const [a, b, other] = [scroller(), scroller(), scroller()];
	scroll(a, "f#0");
	scroll(b, "f#0");
	scroll(other, "f#1");
	scrollTo(a, 300);
	expect(b.scrollLeft).toBe(300);
	expect(other.scrollLeft).toBe(0);
});

test("a table mounted later (the list is windowed) comes in at its hunk's position", () => {
	const scroll = createHunkScroll();
	const a = scroller();
	const first = scroll(a, "f#0");
	scrollTo(a, 120);
	first.destroy();
	const again = scroller();
	scroll(again, "f#0");
	expect(again.scrollLeft).toBe(120);
});

test("side by side, the halves stay put and both are told how far to move their text", () => {
	const scroll = createHunkScroll();
	const a = scroller();
	a.classList.add("side-by-side");
	const first = scroll(a, "f#0");
	scrollTo(a, 90);
	expect(a.style.getPropertyValue("--x")).toBe("90px");
	first.destroy();
	const later = scroller();
	later.classList.add("side-by-side");
	scroll(later, "f#0");
	expect(later.style.getPropertyValue("--x")).toBe("90px");
});
