/**
 * What a role can and cannot do, in words: ONE source for the People screen, the join sheet and the refusals hostd sends.
 * The abilities and which role has which are hostd's (`member_list.roles`, written from `crew/members/roles.rs`); only the
 * words are here, so a screen never says what hostd does not enforce.
 */
import { list, upperFirst } from "#lib/i18n/fmt.ts";
import { m } from "#lib/i18n/m.ts";
import type { RoleRow } from "#lib/crew/people/people.ts";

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
export function canSentence(role: RoleRow): string {
	return list(words(role.can), "unit");
}

/** What `role` cannot do, to follow "cannot". Empty for the owner. */
export function cannotSentence(role: RoleRow): string {
	return list(words(role.cannot), "unit");
}

/** The role as a label (a badge, a picker option, a column): "Operator". In a sentence use `memberRole`. */
export function roleLabel(role: string): string {
	return upperFirst(memberRole(role) ?? role);
}
