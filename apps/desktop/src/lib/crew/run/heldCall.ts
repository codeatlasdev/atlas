/**
 * Owns: what a row of "waiting for you" says of a held call, and whether that is all of it. The call itself comes with
 * its crewmate (`pending_approvals`), never with the list, which a person who may only read sees too. Pure.
 */
import type { Crewmate, PendingApproval } from "#lib/crew.ts";
import type { AttentionEntry } from "#lib/crew/attention.ts";
import { approvalHeadline } from "#lib/crew/chat/approvalHeadline.ts";
import { escapeUnseen, inputOmitted } from "#lib/crew/chat/taskView.ts";
import { grave } from "#lib/chat/risk.ts";
import { m } from "#lib/i18n/m.ts";

/** The longest command a row shows whole. */
const ROOM = 160;
/** What of a `Bash` call changes nothing about what runs. */
const ASIDE = ["command", "description", "timeout"];

/** The call `entry` waits for, once its crewmate was read. */
export const heldCall = (entry: AttentionEntry, mate: Crewmate | undefined): PendingApproval | undefined =>
	(mate?.pending_approvals ?? (mate?.pending_approval ? [mate.pending_approval] : [])).find(
		(pa) => pa.req === entry.answer.req,
	);

/**
 * The row's sentence for the call. `whole`: nothing of the call is left out and nothing in it cannot be taken back, so it
 * can be allowed from the row; the rest is read on its card, which says what it risks.
 */
export function saidCall(pa: PendingApproval | undefined, tool = ""): { text: string; whole: boolean } {
	const wants = (what: string) => m.crew_run_attention_approval({ tool: what });
	if (!pa || inputOmitted(pa.tool_input_omitted)) return { text: wants(tool), whole: false };
	const input = (pa.tool_input ?? {}) as Record<string, unknown>;
	if (pa.tool_name === "Bash" && typeof input.command === "string") {
		const command = input.command.trim();
		const line = command.split(/[\r\n]/, 1)[0].slice(0, ROOM);
		if (line !== command) return { text: wants(`${escapeUnseen(line)}…`), whole: false };
		return {
			text: wants(escapeUnseen(command)),
			whole: !grave(command) && Object.keys(input).every((k) => ASIDE.includes(k)),
		};
	}
	return { text: approvalHeadline(pa.tool_name, pa.tool_input) ?? wants(tool), whole: false };
}
