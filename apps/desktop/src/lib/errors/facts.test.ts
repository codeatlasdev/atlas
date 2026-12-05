// @ts-nocheck bun test runtime types are not part of the app tsconfig
import { expect, test } from "bun:test";
import { gatherContext } from "./context.ts";
import { readFacts, registerFact } from "./facts.ts";
import { detailsText, issueUrl, markdownReport, report, withContext } from "./report.ts";

// #849: the report said only "route /"; the screen and the tour step the person was on were not in it.
const sources = (facts) => ({
	invoke: async () => null,
	nav: { userAgent: "", language: "en" },
	route: "/",
	crumbs: [],
	facts,
});
const base = {
	...report(new Error("The object can not be found here."), { where: "route /" }),
	version: "1.5.0",
};

test("a registered fact is read when asked, an empty or throwing one is left out, and unregistering removes it", () => {
	const off = registerFact("T-live", () => "step 3 of 7 (panel-kpis)");
	const off2 = registerFact("T-empty", () => undefined);
	const off3 = registerFact("T-broken", () => {
		throw new Error("store not ready");
	});
	expect(readFacts()).toMatchObject({ "T-live": "step 3 of 7 (panel-kpis)" });
	expect(readFacts()).not.toHaveProperty("T-empty");
	expect(readFacts()).not.toHaveProperty("T-broken");
	off();
	off2();
	off3();
	expect(readFacts()).not.toHaveProperty("T-live");
});

test("a stale unregister does not remove the registration that replaced it", () => {
	const first = registerFact("T-swap", () => "old");
	const second = registerFact("T-swap", () => "new");
	first();
	expect(readFacts()["T-swap"]).toBe("new");
	second();
});

test("the copied details, the markdown and the issue URL carry the route, the screen and the tour step", async () => {
	const ctx = await gatherContext(
		sources(() => ({ Screen: "crew", Tour: "step 3 of 7 (panel-kpis)", "Crew setup": "step intro" })),
	);
	const r = withContext(base, ctx);
	const details = detailsText(r);
	expect(details).toContain("Route: /");
	expect(details).toContain("Screen: crew");
	expect(details).toContain("Tour: step 3 of 7 (panel-kpis)");
	expect(details).toContain("Crew setup: step intro");
	const md = markdownReport(r);
	expect(md).toContain("- Route: /");
	expect(md).toContain("- Tour: step 3 of 7 (panel-kpis)");
	expect(decodeURIComponent(issueUrl(r).replaceAll("+", " "))).toContain("Tour: step 3 of 7 (panel-kpis)");
});

test("a report without facts has no empty lines for them, and a fact is scrubbed of home paths", async () => {
	const none = withContext(base, await gatherContext(sources(() => ({}))));
	expect(detailsText(none)).not.toContain("Screen:");
	const leaky = withContext(
		base,
		await gatherContext(sources(() => ({ Screen: "file /Users/ana/secret/x.ts" }))),
	);
	expect(detailsText(leaky)).not.toContain("/Users/ana");
});
