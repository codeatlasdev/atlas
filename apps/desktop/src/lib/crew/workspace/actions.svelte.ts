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
import type { Crewmate, PermissionMode } from "#lib/crew.ts";
import { modeOf } from "#lib/crew/permissionMode.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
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

/** What a crewmate's menu can ask for (the same menu on a row, the first mate, a right-click and the chat header). */
export type ContextAction =
	"message" | "profile" | "rename" | "look" | "first_mate" | "delete" | StatusAction;

/** Whether `crewmateId` has a task running now: pausing, archiving or deleting it cancels that task. */
function isWorking(hostKey: string, crewmateId: string): boolean {
	const c = crew.servers.find((h) => h.key === hostKey)?.crewmates.find((x) => x.id === crewmateId);
	return c?.state === "working" || c?.running_task !== undefined;
}

/**
 * A crewmate's menu: "message" shows its chat, "profile", "rename" and "look" open its profile (on the name or the
 * look editor), "first_mate" pins or unpins it. "delete" and "archive" ask first, and so does "pause" while it works
 * (all three cancel its running task, and the question says so); resume and restore go straight to the crew server
 * (the list refreshes from `crewmate_updated`). A refusal is a toast that says why.
 */
export async function handleContextAction(hostKey: string, crewmateId: string, action: ContextAction) {
	const name = () =>
		crew.servers.find((h) => h.key === hostKey)?.crewmates.find((c) => c.id === crewmateId)?.name ?? "";
	switch (action) {
		case "message":
			await crewNav.openChat(hostKey, crewmateId);
			return;
		case "profile":
			crewNav.openProfile(hostKey, crewmateId);
			return;
		case "rename":
			crewNav.openProfile(hostKey, crewmateId, "name");
			return;
		case "look":
			crewNav.openProfile(hostKey, crewmateId, "look");
			return;
		case "first_mate":
			firstMate.toggle(hostKey, crewmateId);
			return;
		case "delete": {
			const ask = isWorking(hostKey, crewmateId)
				? m.crew_nav_confirm_delete_working({ name: name() })
				: m.crew_settings_crewmate_dialog_delete_confirm({ name: name() });
			const label = name();
			if (!(await confirmDialog(ask, { confirmLabel: m.common_action_delete(), destructive: true }))) return;
			await crew
				.deleteCrewmate(hostKey, crewmateId)
				.catch((e) => toast.error(m.crew_nav_delete_failed({ name: label, reason: errText(e) })));
			return;
		}
		case "archive":
			if (
				!(await confirmDialog(m.crew_status_archive_confirm({ name: name() }), {
					confirmLabel: m.crew_status_action_archive(),
					destructive: true,
				}))
			)
				return;
			break;
		case "pause":
			if (
				isWorking(hostKey, crewmateId) &&
				!(await confirmDialog(m.crew_nav_confirm_pause_working({ name: name() }), {
					confirmLabel: m.crew_status_action_pause(),
					destructive: true,
				}))
			)
				return;
			break;
	}
	await crew.setStatus(hostKey, crewmateId, action).catch((e) => toast.error(errText(e)));
}

/** The Mode submenu: switch a crewmate's permission mode; a refusal is a toast, and a working one says when it applies. */
export async function handleMode(hostKey: string, crewmate: Crewmate, mode: PermissionMode) {
	if (modeOf(crewmate) === mode) return;
	const wasRunning = crewmate.state !== "idle";
	try {
		await crew.setMode(hostKey, crewmate.id, mode);
		if (wasRunning) toast.info(m.crew_permission_applies_next());
	} catch (e) {
		toast.error(errText(e));
	}
}

/**
 * The pause / resume button of a group's header in the sidebar: straight to the crew server, a refusal is a toast.
 * Pausing a group cancels the running tasks of its members, so with some at work it asks first.
 */
export async function handleGroupAction(hostKey: string, groupId: string, action: GroupAction, name = "") {
	if (action === "pause") {
		const working = crew.allCrewmates.some(
			(x) => x.hostKey === hostKey && x.crewmate.group === groupId && isWorking(hostKey, x.crewmate.id),
		);
		if (
			working &&
			!(await confirmDialog(m.crew_nav_confirm_group_pause({ name }), {
				confirmLabel: m.crew_status_action_pause(),
				destructive: true,
			}))
		)
			return;
	}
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
