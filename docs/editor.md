---
title: "Code editor"
description: "The editor in Atlas Desktop: language servers, editing shortcuts, find and replace, large files, external changes and the status bar."
---

# Code editor

Atlas Desktop opens text files in a CodeMirror 6 editor with built-in language servers. This page covers what it does, how to configure it and how its performance is kept predictable. The keys are listed in [Desktop settings](desktop-settings.md); shortcuts can be rebound in Settings → Keyboard shortcuts.

## The status bar

Under every text editor:

| Item | Click to |
|---|---|
| `Ln 12, Col 5 (3 selections) (24 selected)` | go to a line (⌃G) |
| `3 errors, 1 warning` | focus the editor at the first problem |
| `Spaces: 2` / `Tab Size: 4` | change the indentation, or convert the file's indentation |
| `UTF-8` | (read-only: Atlas edits UTF-8 text; other files open as binary) |
| `LF` / `CRLF` / `Mixed` | choose the line ending written on save |
| language name | (the syntax mode follows the file name) |
| language server chip | see below |

Above the editor, **breadcrumbs** show the path and the symbols around the caret (from the language server's document symbols, or from the syntax tree when there is none); click a symbol to jump to it.

## Language servers

Atlas runs language servers inside `atlas hostd` (one process per language and project, shared by every open file of it). Supported languages: TypeScript, JavaScript, Rust, Go, Python, PHP, HTML, CSS (SCSS, Less), JSON, YAML and Shell. A server on your `PATH` is used first; otherwise Atlas downloads a pinned, checksum-verified one into `~/.atlas/lsp` the first time you open a file of that language.

The status bar chip is always there for a text file and always says why. Its label is the server's name and version while it runs, or one of the labels below, next to a dot (green running, amber busy or needing attention, red failed, grey off). Hover for the one-sentence reason; click for details and actions:

| Chip | What it means | Actions |
|---|---|---|
| the server's name and version (`rust-analyzer 1.2.3`) | the server is running and completion, diagnostics, hover and go to definition are on; the popover says whether it comes from your `PATH`, was installed by Atlas or is your custom command. There is no separate "Ready" label | **Restart server**, **Open log**, **Language settings** |
| _Starting {server}…_ / _Installing {server}…_ | what is happening, with progress when the server reports it | **Cancel install** (installing), **Open log** |
| _No server_ | Atlas has none for this language; the popover lists the supported ones | **Language settings**, **How language servers work** |
| _Host too old_ / _Updating host…_ | the running `atlas hostd` predates language servers (see below); while it upgrades itself live there are no actions | **Restart terminal host**, **Restart later** |
| _Servers off_ / _Server off_ | `enable_language_servers` is off, or the language is `disabled` | **Turn on**, **Language settings** |
| _Needs Go_ (gopls) / _Needs curl_ | the toolchain to install the server is missing | **Copy command**, **Check again**, **Language settings** |
| _Offline_ | the download failed for lack of a connection | **Retry install**, **Language settings** |
| _Install failed · {server}_ | the install failed; the message says what | **Retry install**, **Open log**, **Language settings** |
| _Not installed · {server}_ | the server is not installed yet | **Install**, **Language settings** |
| _Stopped · {server}_ | the server stopped; the last lines of its log are shown | **Restart server**, **Open log**, **Language settings** |
| _Server not found_ | `lsp.<language>.command` is not on `PATH` | **Language settings**, **Check again** |
| _Outside a project_ | the file is outside every open worktree, so no server serves it | **How language servers work** |

Pressing F12, F2, ⇧F12 or ⌘. in a file with no server explains why once, with the same actions, instead of doing nothing.

### An old terminal host

`atlas hostd` outlives app updates, so after one it can be older than the app. A host from before language servers cannot serve them. Atlas compares them on every connect:

- **A host that supports live upgrade** is replaced automatically. Your terminals keep running and the files reconnect by themselves.
- **An older host with terminals running** cannot hand them over. Atlas never ends a terminal without asking: the chip says _Host too old_ (the popover: _Language features need a newer terminal host_) and offers **Restart terminal host**, which asks _Restart the terminal host?_, lists the running terminals (`title · folder`) and says they will end (**End terminals and restart**), or **Restart later** (asked again on the next app start).
- **No terminal running**: the host is restarted silently.

The terminal host's own lifecycle is documented in [Desktop app](desktop.md#keeping-the-terminal-host-current).

### Configure a server

Settings → Editor → **Languages** lists every server with its state, version and whether it is on your `PATH` or managed by Atlas, and lets you install, update, uninstall, restart it and open its log. For each language you can set a custom `command`, `args`, `initialization_options` and `settings`, or turn it off.

The same settings can live in the project, in `.atlas/settings.json` at the worktree root:

```json
{
  "lsp": {
    "typescript": {
      "command": "/opt/tsserver/bin/typescript-language-server",
      "args": ["--stdio"]
    },
    "rust": { "settings": { "rust-analyzer": { "check": { "command": "check" } } } }
  }
}
```

The project file wins over `~/.atlas/desktop/settings.json` for the language it names; see [Desktop settings](desktop-settings.md#language-servers) for the exact rules. An invalid file is ignored and reported in the status chip.

Server logs are in `~/.atlas/lsp/logs/<server>.log`; the chip's **Open log** shows them.

## Editing

macOS shortcuts (all rebindable where the shell owns the key):

| | |
|---|---|
| Multiple cursors | ⌥-click, ⌘D next occurrence, ⌘⇧L all occurrences, ⌥⌘↑ / ⌥⌘↓ cursor above / below |
| Column selection | ⌥⇧-drag |
| Move / copy line | ⌥↑ ⌥↓ / ⌥⇧↑ ⌥⇧↓ |
| Delete line · select line | ⌘⇧K · ⌘L |
| Comment | ⌘/ line, ⌥⇧A block |
| Indent / outdent | Tab, ⇧Tab, ⌘] ⌘[ |
| Fold | click the gutter, ⌥⌘[ ⌥⌘], fold all and unfold all from the command palette |
| Go to line | ⌃G |
| Expand / shrink selection | ⌥⇧→ / ⌥⇧← |
| Word wrap | ⌥Z |
| Format document | ⇧⌥F |
| Save · save all · revert | ⌘S · ⌥⌘S · Revert file in the toolbar and the command palette |

When the cursor is inside an editor, ⌘/ ⌘[ ⌘] ⌘L and ⌘⇧\ edit the text. The shell commands they normally run (Help, Back, Forward, Logs, Split down) stay in the command palette and the menus.

Also built in: smart indentation, auto-closing brackets, quotes and tags, bracket pair colors, indent guides, rulers (`editor.rulers`), whitespace rendering (`editor.render_whitespace`), matching-bracket and selection highlighting, sticky scroll of the enclosing function or class, and an optional minimap (`editor.minimap`, off by default).

### Find and replace

⌘F opens find, ⌥⌘F or ⌘H adds replace. Toggles for case (Aa), whole word and regex, **in selection** (⌥⌘L), `n of m` counter (capped at 10 000), previous / next, select all matches (⌥Enter), replace and replace all, and a preview of what the current match becomes (regex groups `$1` resolved).

### Saving

Autosave runs 0.5 s after the last edit (⌘S saves at once). On save Atlas trims trailing whitespace and ensures a final newline (`editor.trim_trailing_whitespace_on_save`, `editor.insert_final_newline_on_save`), and writes the file with its own line ending. [`.editorconfig`](https://editorconfig.org) is honored (`indent_style`, `indent_size`, `tab_width`, `end_of_line`, `trim_trailing_whitespace`, `insert_final_newline`) and wins over the preferences. A file's indentation is detected from its content when there is no `.editorconfig`. The undo history of a file lasts as long as its tab is open.

### Format document

⇧⌥F formats the file with its language server. A file no server formats uses the built-in formatter, offline: JSON, JSONC, CSS, SCSS, Less, HTML, Vue, YAML, Markdown, JavaScript, JSX, TypeScript, TSX and GraphQL. It takes the indentation, the final newline and `max_line_length` (80 without it) from `.editorconfig`. A syntax error is shown and the text is left as it was. So is a file the formatter cannot handle reliably, such as HTML that omits end tags, or a result a second run would change again, and a file over 1 MiB or nested too deeply.

### Changes made outside the editor

Atlas watches the open file. If it changes on disk and you have no unsaved edits it reloads (`editor.auto_reload`), keeping the caret. With unsaved edits it asks: **Load from disk** or **Keep my version** (which writes yours over it); autosave pauses meanwhile so it never overwrites the other change silently. A deleted file is reported and saving writes it again. Every save also checks the file against what the editor last read or wrote: if someone changed it first nothing is written (closing the tab then toasts "Not saved: <file> changed on disk"), while the same text with a newer modified time (`touch`, git, a formatter) is not a change.

## Large files

Text files up to 32 MB open. From `editor.large_file_threshold_bytes` (2 MB by default), or when a line is longer than 10 000 characters (minified bundles), the editor switches to a lighter mode and says so in a notice and in the status bar: word wrap, bracket colors, indent guides, sticky scroll, minimap, selection matches, inlay hints and language features are off (the syntax tree is built on demand around what you see, as always). From five times the threshold, or a line over 200 000 characters, syntax highlighting and code folding are off too.

## Layout

The editor always fills its pane, whatever the file holds: the scroll area is the whole pane, horizontal scrolling appears only when a line is longer than the pane, the line numbers stay put while scrolling sideways, and scrolling never moves the window behind it.
