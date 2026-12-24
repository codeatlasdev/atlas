/**
 * The keys that are not commands: the focused terminal's, file editor's and browser tab's. The shortcut sheet and
 * Settings list them read-only, and binding a command onto one warns. It reads the editor's own table, so it loads
 * with the sheet and Settings, never at startup.
 */
import { BINDINGS } from "#lib/editor/keymap.ts";
import { m } from "#lib/i18n/m.ts";
import { IS_MAC, label, normalize } from "#lib/keys.ts";

interface SurfaceGroup {
	id: "terminal" | "editor" | "browser";
	title: string;
	rows: { id: string; label: string; stroke: string }[];
}

type Row = [stroke: string, label: () => string];

const MAC_TERMINAL: Row[] = [
	["cmd-f", () => m.surface_keys_find()],
	["cmd-g", () => m.surface_keys_find_next()],
	["shift-cmd-g", () => m.surface_keys_find_previous()],
	["cmd-c", () => m.common_action_copy()],
	["cmd-a", () => m.surface_keys_select_all()],
	["cmd-k", () => m.surface_keys_clear()],
	["cmd-up", () => m.surface_keys_prompt_previous()],
	["cmd-down", () => m.surface_keys_prompt_next()],
	["cmd-home", () => m.surface_keys_scroll_top()],
	["cmd-end", () => m.surface_keys_scroll_bottom()],
	["cmd-pageup", () => m.surface_keys_page_up()],
	["cmd-pagedown", () => m.surface_keys_page_down()],
	["cmd-=", () => m.surface_keys_font_up()],
	["cmd--", () => m.surface_keys_font_down()],
	["cmd-0", () => m.surface_keys_font_reset()],
	["cmd-d", () => m.surface_keys_split_right()],
	["shift-cmd-d", () => m.surface_keys_split_down()],
	["shift-cmd-y", () => m.surface_keys_select_output()],
	["cmd-backspace", () => m.surface_keys_delete_to_start()],
	["cmd-left", () => m.surface_keys_line_start()],
	["cmd-right", () => m.surface_keys_line_end()],
];

/** Off macOS a terminal takes the Ctrl+Shift chords of GNOME Terminal and Windows Terminal (`cmd` reads as Ctrl). */
const OTHER_TERMINAL: Row[] = [
	["shift-cmd-c", () => m.common_action_copy()],
	["shift-cmd-v", () => m.surface_keys_paste()],
	["shift-cmd-f", () => m.surface_keys_find()],
];

/** A name per editor binding id; a test fails for a binding without one. */
const EDITOR_LABELS: Record<string, () => string> = {
	"editor::SelectNextOccurrence": () => m.surface_keys_next_occurrence(),
	"editor::SelectAllOccurrences": () => m.surface_keys_all_occurrences(),
	"editor::AddCursorAbove": () => m.surface_keys_cursor_above(),
	"editor::AddCursorBelow": () => m.surface_keys_cursor_below(),
	"editor::MoveLineUp": () => m.surface_keys_move_up(),
	"editor::MoveLineDown": () => m.surface_keys_move_down(),
	"editor::CopyLineUp": () => m.surface_keys_copy_up(),
	"editor::CopyLineDown": () => m.surface_keys_copy_down(),
	"editor::DeleteLine": () => m.surface_keys_delete_line(),
	"editor::SelectLine": () => m.surface_keys_select_line(),
	"editor::InsertLineBelow": () => m.surface_keys_line_below(),
	"editor::InsertLineAbove": () => m.surface_keys_line_above(),
	"editor::JoinLines": () => m.surface_keys_join(),
	"editor::InsertBlankLine": () => m.surface_keys_blank_line(),
	"editor::ToggleComment": () => m.surface_keys_comment(),
	"editor::ToggleBlockComment": () => m.surface_keys_block_comment(),
	"editor::Indent": () => m.surface_keys_indent(),
	"editor::Outdent": () => m.surface_keys_outdent(),
	"editor::IndentMore": () => m.surface_keys_indent(),
	"editor::IndentLess": () => m.surface_keys_outdent(),
	"editor::ReindentSelection": () => m.surface_keys_reindent(),
	"editor::Fold": () => m.surface_keys_fold(),
	"editor::Unfold": () => m.surface_keys_unfold(),
	"editor::GoToLine": () => m.surface_keys_go_to_line(),
	"editor::MatchingBracket": () => m.surface_keys_bracket(),
	"editor::ExpandSelection": () => m.surface_keys_expand(),
	"editor::ShrinkSelection": () => m.surface_keys_shrink(),
	"editor::Transpose": () => m.surface_keys_transpose(),
	"editor::Find": () => m.surface_keys_find(),
	"editor::Replace": () => m.surface_keys_replace(),
	"editor::ReplaceH": () => m.surface_keys_replace(),
	"editor::FindNext": () => m.surface_keys_find_next(),
	"editor::FindPrevious": () => m.surface_keys_find_previous(),
};

/** The find bar's option toggles (editor/search.ts). */
const FIND_BAR: Row[] = [
	["alt-cmd-c", () => m.surface_keys_match_case()],
	["alt-cmd-w", () => m.surface_keys_whole_word()],
	["alt-cmd-r", () => m.surface_keys_regexp()],
	["alt-cmd-l", () => m.surface_keys_in_selection()],
];

/** CodeMirror's spelling (`Mod-Shift-ArrowUp`) as a keymap stroke (`shift-cmd-up`). */
const strokeOfBinding = (key: string) =>
	normalize(key.replace("Mod-", "cmd-").replace("Arrow", "")) ?? key.toLowerCase();

/** The groups for this platform, names in the display language. Strokes are canonical (`keys.ts` `normalize`). */
export function surfaceKeys(mac = IS_MAC): SurfaceGroup[] {
	const row = ([stroke, name]: Row) => {
		const s = normalize(stroke) ?? stroke;
		return { id: `${s}:${name()}`, label: name(), stroke: s };
	};
	return [
		{
			id: "terminal",
			title: m.surface_keys_group_terminal(),
			rows: (mac ? MAC_TERMINAL : OTHER_TERMINAL).map(row),
		},
		{
			id: "editor",
			title: m.surface_keys_group_editor(),
			rows: [
				...BINDINGS.map((b): Row => [strokeOfBinding(b.key), EDITOR_LABELS[b.id]]).map(row),
				...FIND_BAR.map(row),
			],
		},
		{
			id: "browser",
			title: m.surface_keys_group_browser(),
			rows: (
				[
					["cmd-l", () => m.surface_keys_address()],
					["cmd-r", () => m.surface_keys_reload()],
				] as Row[]
			).map(row),
		},
	];
}

/** The groups as the sheet draws them, narrowed to `query` (a name or a key label). */
export function surfaceSheet(query = "", mac = IS_MAC) {
	const q = query.trim().toLowerCase();
	return surfaceKeys(mac)
		.map((g) => ({
			title: g.title,
			rows: g.rows
				.map((r) => ({ id: r.id, label: r.label, keys: [label(r.stroke, mac)] }))
				.filter((r) => !q || r.label.toLowerCase().includes(q) || r.keys[0].toLowerCase().includes(q)),
		}))
		.filter((g) => g.rows.length);
}

/** Where `stroke` already does something that is not a command: the surface's name and the action's. */
export function surfaceUse(stroke: string, mac = IS_MAC): { where: string; action: string } | undefined {
	for (const g of surfaceKeys(mac)) {
		const r = g.rows.find((x) => x.stroke === stroke);
		if (r) return { where: g.title, action: r.label };
	}
}
