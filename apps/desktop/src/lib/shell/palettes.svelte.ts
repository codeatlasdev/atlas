/**
 * The four command surfaces of the shell (jump, commands, go-to-file, go-to-symbol): their
 * open state and the item lists each `<Palette>` renders.
 */
import { PALETTE_LIMIT, type PaletteItem } from "#lib/components/Palette.svelte";
import { m } from "#lib/i18n/m.ts";
import { openService, runAction } from "#lib/actions.svelte.ts";
import { fileIcon } from "#lib/icons.ts";
import type { FileIndex } from "#lib/quickOpen.ts";
import { allCommands, noteRun, recent, shortcutFor } from "#lib/keymap.svelte.ts";
import { activeEditor } from "#lib/shell/editors.ts";
import { agents } from "#lib/stores/agents.svelte.ts";
import { worktreeFiles, openFile } from "#lib/stores/files.svelte.ts";
import { store } from "#lib/stores/projects.svelte.ts";
import { ws } from "#lib/stores/workspace.svelte.ts";
import { lspSymbols } from "#lib/lsp/symbols.svelte.ts";
import { ops } from "#lib/symbols.ts";
import { groupCommands } from "#lib/shell/commandOrder.ts";
import { goWorktree, wtLabel } from "#lib/shell/navigate.ts";
import { surface } from "#lib/shell/surface.ts";

/** Open flags for each palette; `quickRev` counts the times "Go to file" got a (new) file list. */
export const palettes = $state({
	jump: false,
	/** The Atlas Crew palette (crewmates + crew commands); ⌘K opens it instead of Jump while the Crew workspace is shown. */
	crew: false,
	commands: false,
	files: false,
	symbols: false,
	quickRev: 0,
});
export const jump = $state.raw<{ go?: typeof import("#lib/shell/goItems.svelte.ts") }>({});

/** What "Go to file" searches: the selected worktree's files, ranked by an index that lives as long as the list does. */
let quick: FileIndex | undefined;

/** ⌘P: load the selected worktree's files, then open the palette. */
export async function openQuick() {
	const w = ws.selected;
	if (!w) return;
	// The ranking code loads with the first ⌘P, not at startup (it is not needed for the first paint).
	const [files, { indexFor }] = await Promise.all([worktreeFiles(w.id), import("#lib/quickOpen.ts")]);
	quick = indexFor(files);
	palettes.quickRev++;
	palettes.files = true;
}

/** Commands hidden from the palette: numbered variants that only exist for key chords. */
const KEY_ONLY = /^(atlas::RecentWorktree|shell::Space\d|pane::ActivateItem\d)/;

/** Registry commands (recent first) plus the current project's services and actions. */
export function commandItems(): PaletteItem[] {
	const items: PaletteItem[] = groupCommands(
		allCommands()
			.filter((c) => !KEY_ONLY.test(c.id))
			.map((c) => ({
				id: c.id,
				label: c.label,
				shortcut: shortcutFor(c.id),
				run: () => (noteRun(c.id), c.run()),
			})),
		recent.ids,
	);
	const cur = store.current;
	// The project's services and actions are offered only where the project is on screen.
	if (!cur || surface() !== "projects") return items;
	for (const s of store.configs[cur.id]?.services.filter((s) => s.target) ?? [])
		items.push({
			id: `svc:${s.name}`,
			group: m.shell_commands_group_project(),
			label:
				s.target!.how === "browser"
					? m.shell_commands_open_service({ name: s.name })
					: m.shell_commands_copy_service_url({ name: s.name }),
			run: () => void openService(s),
		});
	if (cur.running)
		for (const a of store.configs[cur.id]?.actions.filter((a) => !a.session) ?? [])
			items.push({
				id: `action:${a.key}`,
				group: m.shell_commands_group_project(),
				label: a.label,
				run: () => runAction(cur.id, a.key),
			});
	return items;
}

/** "Go to file": the best matches of `q` in the cached file list of the selected worktree; ⇧ opens in a split. */
export function fileItems(q: string): PaletteItem[] {
	void palettes.quickRev;
	const w = ws.selected;
	if (!w || !quick) return [];
	const files = quick.files;
	return quick.top(q, PALETTE_LIMIT).map((n) => {
		const f = files[n];
		const i = f.lastIndexOf("/");
		return {
			id: f,
			group: m.shell_commands_group_files(),
			label: f.slice(i + 1),
			icon: fileIcon(f.slice(i + 1)),
			description: i > 0 ? f.slice(0, i) : undefined,
			run: (split: boolean) => {
				if (split) {
					const g = ws.split(ws.openGroup(w.id).id, "h");
					if (g) ws.focusGroup(g.id);
				}
				openFile(w.id, f);
			},
		};
	});
}

/** "Go to symbol": the outline of the focused pane's editor. */
export function symbolItems(): PaletteItem[] {
	const view = activeEditor();
	if (!view) return [];
	// Language-server symbols (with containers) when the server answered, else the syntax tree's.
	const symbols =
		lspSymbols.view === view && lspSymbols.list
			? lspSymbols.list.map((s) => ({
					...s,
					kind: s.container ? m.shell_commands_symbol_in({ kind: s.kind, container: s.container }) : s.kind,
				}))
			: ops.outline(view.state);
	return symbols.map((s, i) => ({
		id: `${i}`,
		group: m.shell_commands_group_symbols(),
		label: s.name,
		description: m.shell_commands_symbol_line({ kind: s.kind, line: s.line }),
		run: () => {
			ops.reveal(view, s.from);
			view.focus();
		},
	}));
}
