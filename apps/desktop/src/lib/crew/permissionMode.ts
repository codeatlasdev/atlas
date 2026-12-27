/**
 * Permission modes as the desktop shows them: what a crewmate's agent may do without asking (Ask, Accept edits,
 * Bypass), who may switch it, and how an approval is answered (Allow once / Allow for this task / Deny, with a note).
 * Pure (no Svelte): the tests feed it the fixtures hostd's own serializer wrote (`crew_permission_modes.json`).
 *
 * Bypass is amber (`modeIsAmber`) and Full bypass red (`modeIsRed`); an engine that cannot ask (`approval_supported: false`) shows its
 * mode fixed. The answers' limits (`scope`, the 2000-character note) are hostd's contract for `agent_approve`.
 */
import type { ApprovalRail, ApprovalScope, Crewmate, PendingApproval, PermissionMode } from "#lib/crew.ts";
import { m } from "#lib/i18n/m.ts";

export const PERMISSION_MODES: readonly PermissionMode[] = ["ask", "edits", "bypass", "full"];

/** The longest note hostd takes with an answer. */
export const COMMENT_MAX = 2000;

/**
 * The crew-level policy of one crew server (`crew_settings_get`): the mode new crewmates start in, and whether Bypass and
 * Full bypass exist.
 */
export interface CrewPolicy {
	default_approval: PermissionMode;
	allow_bypass: boolean;
	allow_full_bypass: boolean;
}

/** What a crew server that predates permission modes implies (one that predates Full bypass does not offer it: it would refuse it). */
export const DEFAULT_POLICY: CrewPolicy = {
	default_approval: "ask",
	allow_bypass: true,
	allow_full_bypass: true,
};

const isMode = (v: unknown): v is PermissionMode => (PERMISSION_MODES as readonly unknown[]).includes(v);

/** The policy in a `crew_settings_get` / `crew_settings_set` reply; a field an older hostd does not send reads as its default. */
export function parsePolicy(r: {
	default_approval?: unknown;
	allow_bypass?: unknown;
	allow_full_bypass?: unknown;
}): CrewPolicy {
	return {
		default_approval: isMode(r.default_approval) ? r.default_approval : DEFAULT_POLICY.default_approval,
		allow_bypass: typeof r.allow_bypass === "boolean" ? r.allow_bypass : DEFAULT_POLICY.allow_bypass,
		// An older hostd sends no such field and does not know the mode: the picker must not offer what it would refuse.
		allow_full_bypass: typeof r.allow_full_bypass === "boolean" ? r.allow_full_bypass : false,
	};
}

/** The crewmate's mode: hostd's `mode`, or for a crew server that only sends the old `approval` (`auto` is Bypass). */
export function modeOf(c: Pick<Crewmate, "mode" | "approval">): PermissionMode {
	return isMode(c.mode) ? c.mode : c.approval === "auto" ? "bypass" : "ask";
}

/** Whether the person can change this crewmate's mode: an engine without an approval channel is fixed. */
export function modeLocked(c: Pick<Crewmate, "approval_supported">): boolean {
	return c.approval_supported === false;
}

/** Bypass is amber; Ask and Accept edits are neutral. */
export const modeIsAmber = (mode: PermissionMode): boolean => mode === "bypass";

/** Full bypass is red: nothing waits for a person. */
export const modeIsRed = (mode: PermissionMode): boolean => mode === "full";

/** The modes the person can pick: Bypass and Full bypass are hidden while the crew does not allow them. */
export function selectableModes(
	policy: Pick<CrewPolicy, "allow_bypass" | "allow_full_bypass">,
): PermissionMode[] {
	return PERMISSION_MODES.filter(
		(mode) => (mode !== "bypass" || policy.allow_bypass) && (mode !== "full" || policy.allow_full_bypass),
	);
}

export function modeLabel(mode: PermissionMode): string {
	switch (mode) {
		case "ask":
			return m.crew_permission_mode_ask();
		case "edits":
			return m.crew_permission_mode_edits();
		case "bypass":
			return m.crew_permission_mode_bypass();
		case "full":
			return m.fullbypass_mode_name();
	}
}

/** One line per mode for the menu; [modeHint] keeps the full rules. */
export function modeShort(mode: PermissionMode): string {
	switch (mode) {
		case "ask":
			return m.crew_permission_hint_ask();
		case "edits":
			return m.crew_permission_short_edits();
		case "bypass":
			return m.crew_permission_short_bypass();
		case "full":
			return m.fullbypass_mode_short();
	}
}

export function modeHint(mode: PermissionMode): string {
	switch (mode) {
		case "ask":
			return m.crew_permission_hint_ask();
		case "edits":
			return m.crew_permission_hint_edits();
		case "bypass":
			return m.crew_permission_hint_bypass();
		case "full":
			return m.fullbypass_mode_hint();
	}
}

/** Whether choosing `mode` needs the confirmation that names its risk (`confirmFullBypass`). */
export const needsRiskConfirmation = (mode: PermissionMode): boolean => mode === "full";

/** Why a rail held a call that no mode would have allowed. */
export function railText(rail: ApprovalRail): string {
	return rail === "protected_path"
		? m.crew_permission_rail_protected_path()
		: m.crew_permission_rail_no_auto();
}

/** Whether "Allow for this task" exists for this prompt: hostd never lets a grant cover a call a rail held. */
export const canGrantForTask = (pa: Pick<PendingApproval, "rail">): boolean => !pa.rail;

/** How a prompt was answered. */
export interface ApprovalAnswer {
	allow: boolean;
	scope: ApprovalScope;
	/** Free text for the agent; trimmed, and absent when empty. */
	comment?: string;
	/** The `action_hash` of the prompt this answer was given for: hostd refuses it when the call changed. */
	actionHash?: string;
	/**
	 * The `sha256` hostd gave for an input it left out of the event (`tool_input_omitted`), sent once the whole input is on screen:
	 * hostd refuses an Allow of such a call without it (`crew.approval.input_unseen`).
	 */
	inputSha256?: string;
}

/** An answer with its note trimmed and cut to what hostd takes; a deny never carries a scope other than `once`. */
export function makeAnswer(
	allow: boolean,
	scope: ApprovalScope,
	note: string,
	actionHash?: string,
	inputSha256?: string,
): ApprovalAnswer {
	const comment = note.trim().slice(0, COMMENT_MAX);
	return {
		allow,
		scope: allow ? scope : "once",
		...(comment ? { comment } : {}),
		...(actionHash ? { actionHash } : {}),
		...(allow && inputSha256 ? { inputSha256 } : {}),
	};
}

/** The capability a crew server reports in `info.caps` when it binds an answer to the call (`agent_approve {action_hash}`). */
export const APPROVAL_RECORDS_CAP = "approval_records";

/** Whether `info.caps` lists [APPROVAL_RECORDS_CAP]. An older server would drop the hash without a word. */
export function hasApprovalRecordsCap(caps: unknown): boolean {
	return Array.isArray(caps) && caps.includes(APPROVAL_RECORDS_CAP);
}

/**
 * The `agent_approve` arguments of an answer (the routing `host` is added by the store). The hash of the call the
 * answer was given for goes along only to a server that has the capability (`bound`).
 */
export function approveArgs(pane: string, req: string, a: ApprovalAnswer, bound: boolean) {
	return {
		pane,
		req,
		allow: a.allow,
		scope: a.scope,
		...(a.comment ? { comment: a.comment } : {}),
		...(bound && a.actionHash ? { action_hash: a.actionHash } : {}),
		...(a.inputSha256 ? { input_sha256: a.inputSha256 } : {}),
	};
}
