/** The permission modes in our words: the name, and what it means in one line. A mode we do not know keeps its own. */
import { m } from "#lib/i18n/m.ts";

export function modeName(mode: string): string {
	if (mode === "default" || mode === "manual") return m.chat_mode_ask();
	if (mode === "acceptEdits") return m.chat_mode_edits();
	if (mode === "plan") return m.chat_mode_plan();
	if (mode === "auto") return m.chat_mode_auto();
	if (mode === "dontAsk") return m.chat_mode_deny();
	if (mode === "bypassPermissions") return m.crew_permission_mode_bypass();
	return mode;
}

export function modeMeaning(mode: string): string | undefined {
	if (mode === "default" || mode === "manual") return m.chat_mode_ask_about();
	if (mode === "acceptEdits") return m.chat_mode_edits_about();
	if (mode === "plan") return m.chat_mode_plan_about();
	if (mode === "auto") return m.chat_mode_auto_about();
	if (mode === "dontAsk") return m.chat_mode_deny_about();
	if (mode === "bypassPermissions") return m.crew_permission_hint_bypass();
}

/** The mode an engine starts in before it says one: Claude Code's list opens with it. `undefined`: not known. */
export const defaultMode = (modes: readonly string[]) => (modes.includes("manual") ? "manual" : undefined);
