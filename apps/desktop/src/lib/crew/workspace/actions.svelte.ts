/**
 * Crew workspace actions: start recruiting a crewmate (the recruit panel; nothing is created until its offer is
 * accepted) and the row menu's actions.
 */
import { toast } from "@codeatlasdev/ui";
import { marked, undoAction } from "#lib/shell/notice.svelte.ts";
import { errText } from "#lib/api.ts";
import { pickCrewServer, type RecruitSeed } from "#lib/crew/recruit/recruit.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import type { GroupAction } from "#lib/crew/groups.ts";
import { crewServerLabel } from "#lib/crew/sshTarget.ts";
import type { StatusAction } from "#lib/crew/status.ts";
import type { Crewmate, PermissionMode } from "#lib/crew.ts";
import { modeOf, toWire } from "#lib/crew/permissionMode.ts";
import { firstMate } from "#lib/crew/workspace/firstMate.svelte.ts";
import { ownerOnlyReason } from "#lib/crew/people/people.svelte.ts";
import { crew } from "#lib/stores/crew.svelte.ts";
import { m } from "#lib/i18n/m.ts";
import { confirmDialog } from "#lib/stores/ask.svelte.ts";

class Recruit {
	/** The recruit panel is open: the buttons that open it wait. */
	get creating(): boolean {
		return crewNav.panel?.kind === "recruit";
	}

	/**
	 * Open the recruit conversation on the crew server of the click (else the first reachable one), or on this computer
	 * when there is no server.
	 */
	start(seed: RecruitSeed = {}) {
		crewNav.openRecruit({ ...seed, hostKey: seed.hostKey ?? pickCrewServer()?.key ?? "" });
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
			await firstMate.toggle(hostKey, crewmateId).catch((e) => toast.error(errText(e)));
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
		case "archive": {
			// Archiving can be undone (Restore): only a crewmate at work is asked first, since archiving cancels its task.
			if (
				isWorking(hostKey, crewmateId) &&
				!(await confirmDialog(m.crew_status_archive_confirm({ name: name() }), {
					confirmLabel: m.crew_status_action_archive(),
					destructive: true,
				}))
			)
				return;
			const label = name();
			const look = crew.servers
				.find((h) => h.key === hostKey)
				?.crewmates.find((c) => c.id === crewmateId)?.look;
			try {
				await crew.setStatus(hostKey, crewmateId, "archive");
			} catch (e) {
				toast.error(errText(e));
				return;
			}
			marked({ crewmate: { id: crewmateId, name: label, look } }).info(m.crew_nav_archived({ name: label }), {
				action: undoAction(m.common_action_undo(), m.shell_toasts_is_back({ name: label }), () =>
					crew.setStatus(hostKey, crewmateId, "restore"),
				),
			});
			return;
		}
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
	if (toWire(mode, crew.policyOf(hostKey)) === (crewmate.mode ?? modeOf(crewmate))) return;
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
 * Whether this person may pause `h`: its own, or a joined one whose device holds `act` and whose role is the owner's.
 * Hostd refuses the rest: the pause is not offered there.
 */
export function mayPause(h: (typeof crew.servers)[number]): boolean {
	return crew.scopeReason(h.key, "act") === null && ownerOnlyReason(h.key, crewServerLabel(h.name)) === null;
}
