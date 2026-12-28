/**
 * Crew workspace actions: start recruiting a crewmate (the recruit panel; nothing is created until its offer is
 * accepted) and the row menu's actions.
 */
import { toast } from "@codeatlasdev/ui";
import { marked, undoAction } from "#lib/shell/notice.svelte.ts";
import { errText } from "#lib/api.ts";
import { replayCrewOnboarding } from "#lib/crew/crewOnboarding.svelte.ts";
import { pickCrewServer, type RecruitSeed } from "#lib/crew/recruit/recruit.svelte.ts";
import { crewNav } from "#lib/crew/workspace/navigate.svelte.ts";
import type { GroupAction } from "#lib/crew/groups.ts";
import { crewServerLabel } from "#lib/crew/sshTarget.ts";
import type { StatusAction } from "#lib/crew/status.ts";
import type { Crewmate, PermissionMode } from "#lib/crew.ts";
import { confirmFullBypass } from "#lib/crew/fullBypass.ts";
import { modeOf, needsRiskConfirmation } from "#lib/crew/permissionMode.ts";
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
	if (modeOf(crewmate) === mode) return;
	if (needsRiskConfirmation(mode) && !(await confirmFullBypass(crewmate.name))) return;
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
 * Hostd refuses the rest, after the other servers have already paused: the menu leaves them out instead.
 */
export function mayPause(h: (typeof crew.servers)[number]): boolean {
	return crew.scopeReason(h.key, "act") === null && ownerOnlyReason(h.key, crewServerLabel(h.name)) === null;
}

/** What "Pause all" acts on: every crew server that answers and this person may pause (this computer's only when it holds a crew). */
export function pauseTargets(servers: typeof crew.servers = crew.servers): typeof crew.servers {
	return servers.filter(
		(h) => crew.connOf(h) === "ok" && (h.key !== "" || h.crewmates.length > 0) && mayPause(h),
	);
}

/** What the footer's kill switch does now: resume the paused servers this person may resume, else pause the running ones. */
export function pauseSwitch(): { resuming: boolean; targets: typeof crew.servers } {
	const resuming = crew.anyPaused;
	return {
		resuming,
		targets: resuming
			? crew.servers.filter((h) => h.paused === true && mayPause(h))
			: pauseTargets().filter((h) => !h.paused),
	};
}

/** How many crewmates of `servers` have a task running: what pausing them cancels. */
function runningIn(servers: typeof crew.servers): number {
	return servers.reduce(
		(n, h) => n + h.crewmates.filter((c) => c.state === "working" || c.running_task).length,
		0,
	);
}

/**
 * The summary of a pause or resume across servers: one sentence that names which servers did it and which did not and
 * why (`results` are the settled calls, in the order of `servers`). `ok` is false when none did.
 */
export function pauseSummary(
	resuming: boolean,
	servers: { name: string }[],
	results: PromiseSettledResult<unknown>[],
): { ok: boolean; text: string } {
	const label = (h: { name: string }) => crewServerLabel(h.name);
	const done = servers.filter((_, i) => results[i].status === "fulfilled").map(label);
	const failed = servers.filter((_, i) => results[i].status === "rejected").map(label);
	const why = errText(
		(results.find((r) => r.status === "rejected") as PromiseRejectedResult | undefined)?.reason,
	);
	if (failed.length === 0)
		return {
			ok: true,
			text: (resuming ? m.crew_nav_resume_all_ok : m.crew_nav_pause_all_ok)({ servers: done.join(", ") }),
		};
	const args = { done: done.join(", "), failed: failed.join(", "), reason: why };
	if (done.length === 0)
		return { ok: false, text: (resuming ? m.crew_nav_resume_all_failed : m.crew_nav_pause_all_failed)(args) };
	return { ok: false, text: (resuming ? m.crew_nav_resume_all_partial : m.crew_nav_pause_all_partial)(args) };
}

/**
 * The kill switch of the sidebar footer: resume what is paused, or pause every server that answers. Pausing cancels the
 * running tasks, so with some at work it asks first (like pausing one crewmate or one group does). One server failing never
 * leaves the person guessing: every server is tried and one toast says which did and which did not.
 */
export async function togglePauseAll(): Promise<void> {
	const { resuming, targets } = pauseSwitch();
	if (targets.length === 0) return;
	if (!resuming) {
		const count = runningIn(targets);
		if (
			count > 0 &&
			!(await confirmDialog(m.crew_nav_confirm_pause_all({ count }), {
				confirmLabel: m.crew_workspace_sidebar_footer_pause_all(),
				destructive: true,
			}))
		)
			return;
	}
	const results = await Promise.allSettled(
		targets.map((h) => (resuming ? crew.resumeServer(h.key) : crew.pauseServer(h.key))),
	);
	const sum = pauseSummary(resuming, targets, results);
	if (sum.ok) toast.success(sum.text);
	else toast.error(sum.text);
}
