// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { describe, expect, test } from "bun:test";
import shipped from "../../../../../../testdata/crew/crew_default_rules.json";
import { inLocale } from "../../../../test/locale.ts";
import { ruleText } from "./ruleText.ts";

// In pt-BR the approval card showed hostd's English name and reason of the rule that held a call. The fixture is what
// hostd ships (`policy/defaults.rs` writes it in its own test).
describe("the words of a rule that held a call", () => {
	test("every shipped rule reads as hostd wrote it in English and in Portuguese in pt-BR", async () => {
		for (const rule of shipped) {
			const sentence = rule.reason[0].toUpperCase() + rule.reason.slice(1);
			expect(await inLocale("en", () => ruleText(rule))).toEqual({ label: rule.label, reason: sentence });
			const pt = await inLocale("pt-BR", () => ruleText(rule));
			expect(pt.label).not.toBe(rule.label);
			expect(pt.reason).not.toBe(sentence);
		}
	});

	test("a rule the owner wrote is shown as he wrote it, and one with no label by its id", async () => {
		const own = { id: "no-prod", label: "Never deploy production", reason: "people deploy" };
		expect(await inLocale("pt-BR", () => ruleText(own))).toEqual({ label: own.label, reason: own.reason });
		expect(await inLocale("pt-BR", () => ruleText({ id: "x" }))).toEqual({ label: "x", reason: undefined });
	});
});
