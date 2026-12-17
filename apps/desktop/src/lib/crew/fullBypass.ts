/**
 * The confirmation before anything puts a crewmate (or the default of new ones) in Full bypass: it names what the mode
 * risks, so a switch is never one tap. Every desktop door that can set the mode asks it first; hostd refuses the mode to
 * a crewmate's own process, to a chat and to a phone without the `approve` scope, but the words of the risk are ours.
 */
import { confirmDialog } from "#lib/stores/ask.svelte.ts";
import { m } from "#lib/i18n/m.ts";

/** Ask whether to turn Full bypass on for crewmate `name`, or for new crewmates when no name is given. */
export function confirmFullBypass(name?: string): Promise<boolean> {
	return confirmDialog(
		name === undefined ? m.fullbypass_confirm_title_new() : m.fullbypass_confirm_title({ name }),
		{
			description: name === undefined ? m.fullbypass_confirm_body_new() : m.fullbypass_confirm_body({ name }),
			confirmLabel: m.fullbypass_confirm_action(),
			destructive: true,
		},
	);
}
