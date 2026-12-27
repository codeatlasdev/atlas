// The menu's own module: the app loads `permissionMode.ts` at startup, and these lines are only read by the lazy picker.
import type { PermissionMode } from "#lib/crew.ts";
import { m } from "#lib/i18n/m.ts";

/** One line per mode for the menu; `modeHint` keeps the full rules. */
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
