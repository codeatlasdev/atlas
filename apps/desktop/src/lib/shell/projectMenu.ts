/** The project actions of a space dot (right-click): the sidebar row menu's identity, pin, reveal and remove. */

import { api, type ProjectView } from "#lib/api.ts";
import { revealLabel } from "#lib/keys.ts";
import { m } from "#lib/i18n/m.ts";
import type { PointerMenuItem } from "#lib/components/PointerMenu.svelte";
import { removeProject } from "#lib/components/sidebar/projects.ts";
import { identities } from "#lib/stores/identity.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";

/**
 * What a right-click on a project's icon offers. Remove and the icon editor are for the repo itself, never a worktree.
 * `shown`: the strip it is in, to change places there.
 */
export function projectMenuItems(p: ProjectView, shown: readonly ProjectView[] = []): PointerMenuItem[] {
	const items: PointerMenuItem[] = [];
	if (!p.parent)
		items.push({
			label: m.shell_commands_project_menu_change_icon(),
			group: 0,
			run: () => (identities.editing = p.id),
		});
	items.push({
		label: p.pinned ? m.shell_commands_project_menu_unpin() : m.shell_commands_project_menu_pin(),
		group: 0,
		run: () => void store.run("pin", () => api.pin(p.id, !p.pinned)),
	});
	const at = shown.findIndex((s) => s.id === p.id);
	const move = (to: number) => () => void import("./arrange.ts").then((a) => a.moveProject(shown, p.id, to));
	if (at > 0) items.push({ label: m.shell_commands_project_menu_left(), group: 0, run: move(at - 1) });
	if (at >= 0 && at < shown.length - 1)
		items.push({ label: m.shell_commands_project_menu_right(), group: 0, run: move(at + 1) });
	if (!p.missing) {
		items.push({
			label: revealLabel(),
			group: 0,
			run: () => void store.run("reveal", () => api.reveal(p.id)),
		});
	}
	if (!p.parent) {
		items.push({
			label: m.shell_commands_project_menu_remove(),
			group: 1,
			destructive: true,
			run: () => void removeProject(p.id),
		});
	}
	return items;
}
