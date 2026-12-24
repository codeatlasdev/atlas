/** The editor behind the focused pane's active tab (file or atlas.yaml), if it is one. */
import { toast } from "@codeatlasdev/ui";
import { m } from "#lib/i18n/m.ts";
import { loose } from "#lib/stores/loose.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { editors, saveEditor } from "#lib/symbols.ts";

/** Registry key of the focused pane's editor, if its active tab is one. */
function activeEditorKey() {
	if (ws.view === "file") return loose.active ? `loose:${loose.active}` : undefined;
	const w = ws.view === "worktree" ? ws.selected : undefined;
	const t = w && ws.focusedTab(w.id);
	if (t?.kind === "config") return `config:${ws.worktree(t.worktreeId)?.repoId}`;
	return t?.kind === "editor" && t.path ? `${t.worktreeId}:${t.path}` : undefined;
}

export function activeEditor() {
	const key = activeEditorKey();
	return key ? editors.get(key) : undefined;
}

/** ⌘S: write the focused editor now (the autosave timer would do it in 0.5 s). */
export async function saveActive() {
	if (ws.view !== "worktree" && ws.view !== "file") return;
	if (!(await saveEditor(activeEditorKey()))) toast.info(m.shell_commands_nothing_to_save());
}
