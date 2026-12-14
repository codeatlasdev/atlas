/**
 * Crew workspace actions: start recruiting a crewmate (the recruit panel; nothing is created until its offer is
 * accepted) and the row menu's actions.
 */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { pickCrewServer, type RecruitSeed } from "#lib/crew/recruit/recruit.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { parseProjectsInput, type GroupAction } from "#lib/crew/groups.ts";
import type { StatusAction } from "#lib/crew/status.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog, promptDialog } from "#lib/stores/ask.svelte.ts";

class Recruit {
	/** The recruit panel is open: the buttons that open it wait. */
	get creating(): boolean {
		return crewNav.panel?.kind === "recruit";
	}

	/**
	 * Open the recruit conversation on the crew server of the click (else the first reachable one). The crew lives on
	 * a crew server (hosts[0] is this Mac, whose hostd has no crewmate runner): with none, the onboarding sets one up,
	 * and the panel sends there too when the server has no engine ready.
	 */
	start(seed: RecruitSeed = {}) {
		const hostKey = seed.hostKey ?? pickCrewServer()?.key;
		if (hostKey === undefined) {
			replayCrewOnboarding();
			return;
		}
		crewNav.openRecruit({ ...seed, hostKey });
	}
}

export const recruit = new Recruit();

/** What a row's context menu can ask for. */
export type ContextAction = "profile" | "delete" | StatusAction;

/**
 * Row context menu: "profile" opens the crewmate, "delete" and "archive" ask first, and pause / resume / restore
 * go straight to the crew server (the list refreshes from `crewmate_updated`); a refusal is a toast.
 */
export async function handleContextAction(hostKey: string, crewmateId: string, action: ContextAction) {
	const name = () =>
		crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === crewmateId)?.name ?? "";
	if (action === "delete") {
		const ok = await confirmDialog(m.crew_settings_crewmate_dialog_delete_confirm({ name: name() }), {
			confirmLabel: m.common_action_delete(),
			destructive: true,
		});
		if (ok) void crew.deleteCrewmate(hostKey, crewmateId);
	} else if (action === "profile") {
		void crew.select(hostKey, crewmateId);
	} else {
		if (
			action === "archive" &&
			!(await confirmDialog(m.crew_status_archive_confirm({ name: name() }), {
				confirmLabel: m.crew_status_action_archive(),
				destructive: true,
			}))
		)
			return;
		await crew.setStatus(hostKey, crewmateId, action).catch((e) => toast.error(errText(e)));
	}
}

/** The pause / resume button of a group's header in the sidebar: straight to the crew server, a refusal is a toast. */
export async function handleGroupAction(hostKey: string, groupId: string, action: GroupAction) {
	await crew.setGroupStatus(hostKey, groupId, action).catch((e) => toast.error(errText(e)));
}

/**
 * The pencil of a group's header (#806): asks for the group's repositories, one line of URLs, and sends them. Leaving
 * the question (or an empty line) changes nothing; `-` allows any repository. A refusal (a bad URL) is a toast.
 */
export async function handleGroupProjects(hostKey: string, groupId: string, name: string) {
	const current = crew.groupProjects(hostKey, groupId) ?? [];
	const text = await promptDialog(m.crew_workspace_sidebar_group_projects_title({ name }), {
		value: current.join(" "),
		description: m.crew_workspace_sidebar_group_projects_hint(),
		confirmLabel: m.common_action_save(),
	});
	if (text === null) return;
	await crew
		.setGroupProjects(hostKey, groupId, parseProjectsInput(text))
		.catch((e) => toast.error(errText(e)));
}
