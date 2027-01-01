// @ts-nocheck bun test runtime types are not part of the app tsconfig
import "../../../../test/setup.ts";
import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { inLocale } from "../../../../test/locale.ts";

// The role table is what hostd really sends (`testdata/crew/member_list_roles.json`, written by the hostd test
// `the_member_commands_refuse_what_cannot_be_and_survive_a_restart`); only the words are ours.
const table = JSON.parse(
	readFileSync(join(import.meta.dir, "../../../../../../testdata/crew/member_list_roles.json"), "utf8"),
);
const role = (name: string) => table.roles.find((r) => r.role === name);

const { canSentence, cannotSentence, memberAbility } = await import("./roleText.ts");

// Incident (join sheet, invite dialog, copied message): the "cannot" sentence was 9 abilities in a row, six lines of
// "rail", "Bypass" and the like, for a person who has never seen the owner's settings.
const JARGON = /\brails?\b|bypass|co-authored|\bpolicy\b/i;

test("what an operator cannot do is three short groups in plain words, not nine abilities", () => {
	const said = cannotSentence(role("operator"));
	expect(said).toBe(
		"change what crewmates may do on their own, manage secrets and budgets, or manage the server, its crewmates and its members",
	);
	expect(said).not.toMatch(JARGON);
	expect(said.length).toBeLessThan(140);
});

test("a viewer's list says the tasks too, so nothing a role cannot do is left unsaid by the grouping", () => {
	const said = cannotSentence(role("viewer"));
	expect(said).toBe(
		"take part in tasks and approvals, change what crewmates may do on their own, manage secrets and budgets, or manage the server, its crewmates and its members",
	);
});

test("a group is only said when the role lacks all of it; the rest are said one by one", () => {
	// Budgets without secrets is not "secrets and budgets".
	expect(cannotSentence({ cannot: ["budgets", "settings"] })).toBe(
		"change or raise a budget or change the server's settings",
	);
	expect(cannotSentence({ cannot: ["secrets", "budgets"] })).toBe("manage secrets and budgets");
	expect(cannotSentence({ cannot: ["task", "answer", "mode"] })).toBe("take part in tasks and approvals");
	expect(cannotSentence({ cannot: ["task"] })).toBe("start and cancel tasks");
	expect(cannotSentence({ cannot: ["teleport", "secrets"] })).toBe("manage secrets");
	expect(cannotSentence({ cannot: [] })).toBe("");
	expect(cannotSentence(role("owner"))).toBe("");
});

test("what a role can do keeps the abilities one by one, in hostd's order, without jargon", () => {
	expect(canSentence(role("operator"))).toBe(
		"see crewmates, tasks and the audit, start and cancel tasks, answer cards and approvals, switch a crewmate between asking and editing without asking",
	);
	for (const id of table.abilities.map((a) => a.id)) expect(memberAbility(id)).not.toMatch(JARGON);
});

test("pt-BR says the same groups in Portuguese", async () => {
	await inLocale("pt-BR", () => {
		const said = cannotSentence(role("operator"));
		expect(said).toBe(
			"mudar o que os crewmates podem fazer por conta própria, gerenciar segredos e orçamentos ou gerenciar o servidor, seus crewmates e seus membros",
		);
		expect(said).not.toMatch(JARGON);
	});
});
