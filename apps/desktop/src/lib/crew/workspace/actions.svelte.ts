/**
 * Crew workspace actions: recruit a new crewmate (on the first reachable crew server, reusing its engine) and delete
 * one. `recruit.creating` is the in-flight flag the buttons disable on.
 */
import { toast } from "@codeatlasdev/ui";
import { errText } from "#lib/api.ts";
import { randomLook } from "#lib/crew/look.ts";
import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { isCrewServerKey } from "#lib/crew/sshTarget.ts";
import { parseProjectsInput, type GroupAction } from "#lib/crew/groups.ts";
import type { StatusAction } from "#lib/crew/status.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog, promptDialog } from "#lib/stores/ask.svelte.ts";

class Recruit {
	creating = $state(false);

	async start() {
		if (this.creating) return;
		this.creating = true;
		const pending = crew.pendingProjectLink;
		try {
			// The crew lives on a crew server (hosts[0] is this Mac, whose hostd has no crewmate runner), and hostd requires an
			// engine: reuse the crew server's crewmates' one. No crew server or no engine yet → the onboarding sets both up.
			const server =
				crew.servers.find((h) => isCrewServerKey(h.key) && h.ok) ??
				crew.servers.find((h) => isCrewServerKey(h.key));
			const agent = server?.crewmates.find((b) => b.agent)?.agent ?? "";
			if (!server || !agent) {
				replayCrewOnboarding();
				return;
			}
			const hostKey = server.key;
			const id = await crew.createCrewmate(hostKey, {
				name: pending ? `${pending.name} Crewmate` : "New crewmate",
				role: "",
				agent,
				look: randomLook(),
				setup_step: "name",
			});
			if (pending) {
				await crew.updateCrewmate(hostKey, id, { project: pending });
				crew.pendingProjectLink = null;
			}
			await crew.select(hostKey, id);
		} catch (e) {
			toast.error(errText(e));
		} finally {
			this.creating = false;
		}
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
