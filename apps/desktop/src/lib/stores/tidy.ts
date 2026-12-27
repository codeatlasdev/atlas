/** What a reconcile of the project list did (`projects_tidy`, #1437), said once, with Undo. */
import { toast } from "@codeatlasdev/ui";
import { undoAction } from "#lib/shell/notice.svelte.ts";
import { api, errText, type TidyReport } from "#lib/api.ts";
import { m } from "#lib/i18n/m.ts";

/** Toast what left or moved; nothing when nothing did. Returns whether anything changed. */
export function announceTidy(r: TidyReport, refresh: () => unknown): boolean {
	const removed = r.removed.length;
	const moved = r.moved.length;
	if (!removed && !moved) return false;
	const movedLine = moved ? m.sidebar_tidy_moved({ count: moved }) : undefined;
	toast.info(removed ? m.sidebar_tidy_removed({ count: removed }) : movedLine!, {
		description: removed ? movedLine : undefined,
		action: undoAction(m.common_action_undo(), m.shell_toasts_undone(), () =>
			api.tidyUndo(r.batch).then(refresh),
		),
	});
	return true;
}
