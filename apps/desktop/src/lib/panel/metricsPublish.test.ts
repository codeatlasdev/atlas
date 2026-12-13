// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../test/setup.ts";
import { expect, test } from "bun:test";
import views from "../__fixtures__/project-views.json";

// `metrics` is one store for the process and throttles the charts' revision by the time of its last publish. A sample
// stamped before that (the system clock stepped back) never published until the clock passed the old stamp: every chart
// froze. In the suite, panelRows.test.ts samples at the wall clock and liveCharts.test.ts at a fixed one in 2023 (#1186).
const { store } = await import("#lib/stores/projects.svelte.ts");
const { metrics } = await import("./metrics.svelte.ts");

test("a sample stamped before the last publish still publishes: the clock stepping back does not freeze the charts", () => {
	const project = {
		...views.detected,
		id: "clockback",
		name: "clockback",
		root: "/p/clockback",
		running: true,
	};
	store.projects = [project];
	store.live.clockback = { services: [], mode: "up", tunnel: null, events: [], operation: null };
	const now = Date.now();
	metrics.sample(now);
	const before = metrics.rev;
	metrics.sample(now - 3_600_000);
	expect(metrics.rev).toBe(before + 1);
	metrics.sample(now - 3_600_000 + 100);
	expect(metrics.rev).toBe(before + 1);
});
