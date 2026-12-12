// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { inLocale } from "../../../../test/locale.ts";
import { m } from "#lib/i18n/m.ts";

// The summary a team column shows next to its name (crew_org_team_rules[_budget]): a team with one rule read "1 rules".
test("the team policy summary agrees with its count, in both languages", async () => {
	expect(m.crew_org_team_rules({ count: 1 })).toBe("1 rule");
	expect(m.crew_org_team_rules({ count: 3 })).toBe("3 rules");
	expect(m.crew_org_team_rules_budget({ count: 1 })).toBe("1 rule and a budget");
	expect(m.crew_org_team_rules_budget({ count: 2 })).toBe("2 rules and a budget");
	await inLocale("pt-BR", () => {
		expect(m.crew_org_team_rules({ count: 1 })).toBe("1 regra");
		expect(m.crew_org_team_rules({ count: 2 })).toBe("2 regras");
		expect(m.crew_org_team_rules_budget({ count: 1 })).toBe("1 regra e um orçamento");
		expect(m.crew_org_team_rules_budget({ count: 0 })).toBe("Nenhuma regra e um orçamento");
	});
});
