/**
 * What a role can and cannot do, in words: ONE source for the People screen, the join sheet and the refusals hostd sends.
 * The abilities and which role has which are hostd's (`member_list.roles`, written from `crew/members/roles.rs`); only the
 * words are here, so a screen never says what hostd does not enforce.
 */
import { list, upperFirst } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";

/** A role of a crew server's member in words (`member_list.roles`); `undefined` for one this app does not know. */
export function memberRole(role: string | undefined): string | undefined {
	switch (role) {
		case "owner":
			return m.hostd_member_role_owner();
		case "operator":
			return m.hostd_member_role_operator();
		case "viewer":
			return m.hostd_member_role_viewer();
		default:
			return undefined;
	}
}

/** What an ability of `member_list.abilities` lets a role do, worded to follow "To". */
export function memberAbility(ability: string | undefined): string | undefined {
	switch (ability) {
		case "see":
			return m.hostd_member_ability_see();
		case "task":
			return m.hostd_member_ability_task();
		case "answer":
			return m.hostd_member_ability_answer();
		case "mode":
			return m.hostd_member_ability_mode();
		case "rails":
			return m.hostd_member_ability_rails();
		case "policy":
			return m.hostd_member_ability_policy();
		case "budgets":
			return m.hostd_member_ability_budgets();
		case "secrets":
			return m.hostd_member_ability_secrets();
		case "bypass":
			return m.hostd_member_ability_bypass();
		case "settings":
			return m.hostd_member_ability_settings();
		case "crew":
			return m.hostd_member_ability_crew();
		case "members":
			return m.hostd_member_ability_members();
		case "merge":
			return m.hostd_member_ability_merge();
		case "computer":
			return m.hostd_member_ability_computer();
		default:
			return undefined;
	}
}

/** The abilities of `names`, worded, in hostd's order; one this app does not know is left out rather than shown raw. */
function words(names: string[]): string[] {
	return names.flatMap((a) => memberAbility(a) ?? []);
}

/** "see crewmates, tasks and the audit, start and cancel tasks…": what `role` can do, to follow "can". Empty when none. */
export function canSentence(role: { can: string[] }): string {
	return list(words(role.can), "unit");
}

/**
 * What a person who has never seen the owner's settings reads as "cannot": the abilities a role lacks, said in a few
 * groups instead of one by one (the owner's nine abilities were six lines of text). A group is said only when the role
 * lacks every ability in it; the rest are said alone. Only the wording lives here: which abilities a role lacks is hostd's.
 */
const GROUPS: { abilities: readonly string[]; say: () => string }[] = [
	{ abilities: ["task", "answer", "mode"], say: () => m.hostd_member_group_work() },
	{ abilities: ["rails", "policy", "bypass"], say: () => m.hostd_member_group_guards() },
	{ abilities: ["secrets", "budgets"], say: () => m.hostd_member_group_money() },
	{
		abilities: ["settings", "crew", "members", "merge", "computer"],
		say: () => m.hostd_member_group_server(),
	},
];

/** What `role` cannot do, to follow "cannot": groups where it lacks the whole group, else the single abilities. Empty for the owner. */
export function cannotSentence(role: { cannot: string[] }): string {
	const known = role.cannot.filter((a) => memberAbility(a) !== undefined);
	const grouped = new Set<string>();
	const said: { at: number; text: string }[] = [];
	for (const g of GROUPS) {
		if (!g.abilities.every((a) => known.includes(a))) continue;
		g.abilities.forEach((a) => grouped.add(a));
		said.push({ at: Math.min(...g.abilities.map((a) => known.indexOf(a))), text: g.say() });
	}
	known.forEach((a, at) => grouped.has(a) || said.push({ at, text: memberAbility(a) ?? "" }));
	return list(
		said.sort((a, b) => a.at - b.at).map((x) => x.text),
		"disjunction",
	);
}

/** The role as a label (a badge, a picker option, a column): "Operator". In a sentence use `memberRole`. */
export function roleLabel(role: string): string {
	return upperFirst(memberRole(role) ?? role);
}
