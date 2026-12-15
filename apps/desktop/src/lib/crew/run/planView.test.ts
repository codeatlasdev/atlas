// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { afterEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { flushSync, mount, unmount } from "svelte";
import { applyRun, parseRunLine } from "#lib/crew/runEvents.ts";
import { planView } from "./planView.ts";

// The checklist as hostd writes it (testdata/crew/crew_run_plan.json, from the Rust test that runs a claude task keeping
// a todo list) folded by the real run reducer, then the view model and the real component on top of it.
const planned = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/crew_run_plan.json"), "utf8"),
);
const stateAt = (lines) => {
	let state;
	for (const raw of lines) state = applyRun(state, parseRunLine(raw)).state;
	return state;
};
const plans = planned.filter((l) => l.event.type === "plan");
const first = stateAt(planned.slice(0, planned.indexOf(plans[0]) + 1)).plan;
const last = stateAt(planned).plan;

describe("planView", () => {
	test("counts what is done and points at the item the agent is on", () => {
		expect(planView(first)).toMatchObject({ done: 0, total: 3, current: 0 });
		expect(planView(last)).toMatchObject({ done: 1, total: 3, current: 1 });
	});

	test("with nothing active the current item is the first pending one; when all is done there is none", () => {
		const items = (...s) => s.map((status, i) => ({ text: `t${i}`, status }));
		expect(planView(items("done", "pending", "pending")).current).toBe(1);
		expect(planView(items("done", "done")).current).toBeUndefined();
		expect(planView(items("done", "done"))).toMatchObject({ done: 2, total: 2 });
	});

	test("no plan, or one the agent cleared, is no checklist", () => {
		expect(planView(undefined)).toBeUndefined();
		expect(planView([])).toBeUndefined();
	});
});

let done;
afterEach(() => {
	done?.();
	done = undefined;
});

describe("PlanChecklist", () => {
	test("renders the real snapshot: N of M, struck done item, the current one marked, pending left plain", async () => {
		const { default: PlanChecklist } = await import("./PlanChecklist.svelte");
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(PlanChecklist, { target, props: { plan: last } }));
		done = () => (unmount(app), target.remove());
		const items = [...target.querySelectorAll("li")];
		expect(items.map((li) => li.dataset.status)).toEqual(["done", "active", "pending"]);
		expect(items[0].textContent).toContain("Read the code");
		expect(items[1].getAttribute("aria-current")).toBe("step");
		expect(items[1].querySelector(".text").classList.contains("crew-shimmer")).toBe(true);
		expect(items[0].querySelector(".text").classList.contains("crew-shimmer")).toBe(false);
		expect(items[2].getAttribute("aria-current")).toBeNull();
		expect(target.querySelector(".count").textContent).toBe("1 of 3");
		expect(target.querySelector("section").getAttribute("aria-label")).toBe("Plan");
	});

	test("nothing is drawn for a task with no plan", async () => {
		const { default: PlanChecklist } = await import("./PlanChecklist.svelte");
		const target = document.createElement("div");
		document.body.append(target);
		const app = flushSync(() => mount(PlanChecklist, { target, props: { plan: undefined } }));
		done = () => (unmount(app), target.remove());
		expect(target.querySelector("section")).toBeNull();
	});
});
