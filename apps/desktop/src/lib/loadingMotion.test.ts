// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../test/setup.ts";
import { afterEach, beforeEach, expect, test } from "bun:test";
import { loadKitStyles, loadStyles, loops } from "../../test/motion.ts";
import { realKitComponent } from "../../test/uiKit.ts";

// Incident (#815): a chat tab whose agent had not said `ready` yet kept the kit's <Spinner> turning for as long as the
// process took, and one running CSS animation holds WebKitGTK's web process -> UI process -> compositor pipeline at 60 fps:
// 16-30 % of a core (release, GPU sway) against 0.3 % for the same tab without it, ~100 times the cost of a resting tab.
// A loading indicator shows that something is happening; it does not have to keep turning for minutes. It moves for a few
// seconds, then rests as a still shape (the text next to it says what is going on). Real kit components and real compiled
// CSS, the cascade as the browser resolves it: the kit's rules sit in an `@layer`, the app's `app.css` does not and wins.
const { flushSync, mount, unmount } = await import("svelte");

const src = (p: string) => new URL(p, import.meta.url).pathname;
let done: (() => void)[] = [];
// app.html marks Linux on <html>; the cap on the kit's own loops is for that engine only.
beforeEach(() => document.documentElement.classList.add("linux"));
afterEach(() => {
	done.forEach((f) => f());
	done = [];
	document.documentElement.classList.remove("linux");
});

async function render(component, props, { kit = [], css = [] }: { kit?: string[]; css?: string[] } = {}) {
	done.push(await loadKitStyles(kit));
	done.push(await loadStyles(css.map(src), [src("../app.css")]));
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(component, { target, props }));
	done.push(() => (unmount(app), target.remove()));
	return target;
}

/** It turns long enough to be seen (>= 2 s), then stops within 15 s. */
function movesThenRests(l: { seconds: number; count: number }) {
	const total = l.seconds * l.count;
	return Number.isFinite(total) && total >= 2 && total <= 15;
}

test("the kit's spinner turns for a few seconds, then rests", async () => {
	const Spinner = await realKitComponent("Spinner");
	const t = await render(Spinner, { size: 24 }, { kit: ["Spinner"] });
	const l = loops(t);
	expect(l.map((x) => x.label.split(".svelte-")[0])).toEqual(["svg.ca-spinner"]);
	expect(l.every(movesThenRests), JSON.stringify(l)).toBe(true);
});

test("a skeleton and an indeterminate progress bar sweep for a few seconds, then rest", async () => {
	const Skeleton = await realKitComponent("Skeleton");
	const Progress = await realKitComponent("Progress");
	const sk = loops(await render(Skeleton, { variant: "rounded", height: 14 }, { kit: ["Skeleton"] }));
	expect(sk.length).toBeGreaterThan(0);
	expect(sk.every(movesThenRests), JSON.stringify(sk)).toBe(true);
	const pr = loops(
		await render(
			Progress,
			{ indeterminate: true, label: "x" },
			{ kit: ["Progress", "Progress/ProgressBar"] },
		),
	);
	expect(pr.length).toBeGreaterThan(0);
	expect(pr.every(movesThenRests), JSON.stringify(pr)).toBe(true);
});

test("a service that is starting spins its ring for a few seconds, then rests", async () => {
	const StatusRing = (await import("./components/StatusRing.svelte")).default;
	const t = await render(StatusRing, { state: "starting" }, { css: ["./components/StatusRing.svelte"] });
	const l = loops(t);
	expect(l.length).toBeGreaterThan(0);
	expect(l.every(movesThenRests), JSON.stringify(l)).toBe(true);
});

test("the loop resolver ranks the kit's layered rule below the app's, and reads shorthand and longhands in order", async () => {
	const Spinner = await realKitComponent("Spinner");
	// Without app.css the kit's own `infinite` is what runs: the resolver must see it (this is the failing state of #815).
	done.push(await loadKitStyles(["Spinner"]));
	const target = document.createElement("div");
	document.body.append(target);
	const app = flushSync(() => mount(Spinner, { target, props: {} }));
	done.push(() => (unmount(app), target.remove()));
	const l = loops(target);
	expect(l).toHaveLength(1);
	expect(l[0].count).toBe(Infinity);
	expect(l[0].seconds).toBeCloseTo(0.8);
});

test("the sidebar's warning dot and a drawer row's in-flight dot pulse for a few seconds, then rest", async () => {
	const StatusDot = (await import("./panel/StatusDot.svelte")).default;
	const dot = await render(StatusDot, { tone: "info", pulse: true }, { css: ["./panel/StatusDot.svelte"] });
	expect(loops(dot).length).toBeGreaterThan(0);
	expect(loops(dot).every(movesThenRests), JSON.stringify(loops(dot))).toBe(true);
	const warn = document.createElement("span");
	warn.className = "dot warn";
	document.body.append(warn);
	done.push(() => warn.remove());
	expect(loops(warn).length).toBeGreaterThan(0);
	expect(loops(warn).every(movesThenRests), JSON.stringify(loops(warn))).toBe(true);
});

test("the browser tab's load bar sweeps for a few seconds, then rests", async () => {
	done.push(await loadStyles([], [src("../app.css")]));
	const bar = document.createElement("div");
	bar.className = "native-load";
	document.body.append(bar);
	done.push(() => bar.remove());
	const l = loops(bar);
	expect(l.length).toBeGreaterThan(0);
	expect(l.every(movesThenRests), JSON.stringify(l)).toBe(true);
});

// UX audit row 10: the WebKitGTK cap applied on macOS too, where after ~8 s a long search or clone looked hung.
test("off Linux the spinner and the skeleton keep moving for as long as they are shown", async () => {
	document.documentElement.classList.remove("linux");
	const Spinner = await realKitComponent("Spinner");
	const Skeleton = await realKitComponent("Skeleton");
	for (const l of [
		loops(await render(Spinner, { size: 24 }, { kit: ["Spinner"] })),
		loops(await render(Skeleton, { variant: "rounded", height: 14 }, { kit: ["Skeleton"] })),
	]) {
		expect(l.length).toBeGreaterThan(0);
		expect(l[0].count).toBe(Infinity);
	}
});
