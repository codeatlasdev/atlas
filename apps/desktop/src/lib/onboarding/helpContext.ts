/** What Help says about the screen in front of the person: its name, what it is for and the docs page of it. */
import { crewView } from "#lib/crew/crewView.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { m } from "#lib/i18n/m.ts";

export interface ScreenHelp {
	title: string;
	body: string;
	/** Slug of the docs page (`docsPage`). */
	doc: string;
}

const help = (title: string, body: string, doc: string): ScreenHelp => ({ title, body, doc });

export function screenHelp(): ScreenHelp {
	switch (ws.view) {
		case "worktree":
			return help(m.onboarding_help_project_title(), m.onboarding_help_project_body(), "desktop");
		case "project":
			return help(m.onboarding_help_overview_title(), m.onboarding_help_overview_body(), "concepts");
		case "agents":
			return help(m.shell_commands_agents(), m.onboarding_help_agents_body(), "parallel-agents");
		case "waiting":
			return help(m.chat_decision_region(), m.onboarding_help_waiting_body(), "agents");
		case "computers":
			return help(m.place_computers_title(), m.onboarding_help_computers_body(), "crew");
		case "channel":
			return help(m.channels_title(), m.onboarding_help_channel_body(), "agents");
		case "file":
			return help(m.onboarding_help_file_title(), m.onboarding_help_file_body(), "editor");
	}
	if (crewNav.panel?.kind === "settings")
		return help(m.crew_workspace_sidebar_footer_servers(), m.onboarding_help_server_body(), "crew");
	if (!crewNav.panel && crewView.value === "board")
		return help(m.crew_workspace_view_bar_board(), m.onboarding_help_board_body(), "crew");
	if (!crewNav.panel && crewView.value === "organization")
		return help(m.crew_org_title(), m.onboarding_help_organization_body(), "crew");
	return help(m.onboarding_help_crew_title(), m.onboarding_help_crew_body(), "crew");
}
