/** What a reconcile of the project list did (`projects_tidy`, #1437), said once, with Undo. */
import { toast } from "@codeatlasdev/ui";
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
		action: {
			label: m.common_action_undo(),
			onClick: () =>
				void api
					.tidyUndo(r.batch)
					.then(refresh)
					.catch((e) => toast.error(errText(e))),
		},
	});
	return true;
}
