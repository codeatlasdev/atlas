/**
 * Owns: the three ways to begin that an empty thread offers as its first-task card, from what the crewmate is for (its
 * stored role, which is English or the person's own words: `crewSetup.roleText`) and what it works on. Nothing here
 * sends.
 */
import { roleKeyOf } from "#lib/crew/crewSetup.ts";
import { m } from "#lib/i18n/m.ts";

export function startersFor(role: string, project: string | null, fromChat = false): string[] {
	// Its role is how the person wants it to work, not a job to begin: what there is to do is in that chat.
	if (fromChat)
		return [
			m.crew_conv_starter_go_on(),
			...(project ? [m.crew_conv_starter_explain({ project })] : []),
			m.crew_conv_starter_can_do(),
		];
	// A job in the person's own words ("Revisar os PRs do atlas") is the first thing to offer: it is what it is for.
	const own = role.trim();
	if (own && roleKeyOf(own) === "other") {
		const rest = project
			? [m.crew_conv_starter_explain({ project }), m.crew_conv_starter_can_do()]
			: [m.crew_conv_starter_can_do(), m.crew_conv_starter_need()];
		return [own, ...rest];
	}
	if (!project)
		return [m.crew_conv_starter_can_do(), m.crew_conv_starter_need(), m.crew_conv_starter_about()];
	switch (roleKeyOf(role)) {
		case "review":
			return [
				m.crew_conv_starter_review_pr({ project }),
				m.crew_conv_starter_review_open({ project }),
				m.crew_conv_starter_explain({ project }),
			];
		case "ci":
			return [
				m.crew_conv_starter_failing_ci({ project }),
				m.crew_conv_starter_flaky({ project }),
				m.crew_conv_starter_explain({ project }),
			];
		case "changelog":
			return [
				m.crew_conv_starter_changelog({ project }),
				m.crew_conv_starter_release_notes({ project }),
				m.crew_conv_starter_explain({ project }),
			];
		default:
			return [
				m.crew_conv_starter_explain({ project }),
				m.crew_conv_starter_review_pr({ project }),
				m.crew_conv_starter_failing_ci({ project }),
			];
	}
}
