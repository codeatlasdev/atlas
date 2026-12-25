//! Keyboard, paste and scrolling commands, plus prompt navigation (OSC 133) and clear.

use atlas_term::input::{self, Mods};

use super::with_term;

/// A key from the webview: `text` for printable input (IME/dead keys already
/// composed), else the DOM `key` name with modifiers. `meta` (⌘) is only sent for the
/// macOS line-editing chords (⌘⌫ ⌘← ⌘→); every other ⌘ chord is an app shortcut.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub fn term_key(
    tab: String,
    key: String,
    text: Option<String>,
    shift: bool,
    alt: bool,
    ctrl: bool,
    meta: Option<bool>,
) -> Result<bool, String> {
    let sh = with_term(&tab)?;
    // ⇧PgUp / ⇧PgDn page through the scrollback (Terminal.app, iTerm2, xterm); on the
    // alternate screen the program owns the keys and gets `CSI 5;2~` as usual.
    if text.is_none()
        && shift
        && !alt
        && !ctrl
        && let Some(up) = input::shift_page(&key, sh.vt.mode())
    {
        sh.vt.scroll_page(up);
        sh.redraw();
        return Ok(true);
    }
    let bytes = match text {
        Some(t) => input::text(&t, sh.vt.mode()),
        None => {
            let m = Mods {
                shift,
                alt,
                ctrl,
                meta: meta.unwrap_or(false),
            };
            match input::key(&key, m, sh.vt.mode()) {
                Some(b) => b,
                None => return Ok(false),
            }
        }
    };
    sh.input(&bytes);
    Ok(true)
}

#[tauri::command]
pub fn term_paste(tab: String, text: String) -> Result<(), String> {
    let sh = with_term(&tab)?;
    sh.input(&input::paste(&text, sh.vt.mode()));
    Ok(())
}

/// ⌘V: paste whatever the pasteboard holds (text, copied files, or an image the program
/// reads itself), decided by `input::paste_clipboard`.
#[tauri::command]
pub fn term_paste_clipboard(tab: String) -> Result<(), String> {
    let sh = with_term(&tab)?;
    if let Some(bytes) = input::paste_clipboard(&super::read_clipboard(), sh.vt.mode()) {
        sh.input(&bytes);
    }
    Ok(())
}

/// Middle click on Linux: paste the PRIMARY selection (what was last selected anywhere, in any app), the X11 and
/// Wayland convention. Text only: PRIMARY holds no files or images. An empty or missing selection pastes nothing.
#[tauri::command]
pub fn term_paste_primary(tab: String) -> Result<(), String> {
    let sh = with_term(&tab)?;
    let clip = input::Clipboard::classify(vec![], super::read_primary(), false);
    // The same paste rules as Ctrl+Shift+V: bracketed paste when the program asked, control characters made safe.
    if let Some(bytes) = input::paste_clipboard(&clip, sh.vt.mode()) {
        sh.input(&bytes);
    }
    Ok(())
}

/// The pointer is on (or left) the scrollbar's edge: its thumb shows meanwhile.
#[tauri::command]
pub fn term_thumb(tab: String, held: bool) -> Result<(), String> {
    with_term(&tab)?.update(|s| {
        s.thumb_held = held;
        s.dirty = true;
    });
    Ok(())
}

/// Where `term_scroll_to` goes (⌘Home / ⌘End / ⌘PgUp / ⌘PgDn, Ghostty's scroll_* actions).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ScrollTo {
    Top,
    Bottom,
    PageUp,
    PageDown,
    /// This many lines up from the live bottom (the scrollbar).
    Offset(u32),
}

#[tauri::command]
pub fn term_scroll_to(tab: String, to: ScrollTo) -> Result<(), String> {
    let sh = with_term(&tab)?;
    match to {
        ScrollTo::Top => sh.vt.scroll_to_top(),
        ScrollTo::Bottom => sh.vt.scroll_to_bottom(),
        ScrollTo::PageUp => sh.vt.scroll_page(true),
        ScrollTo::PageDown => sh.vt.scroll_page(false),
        ScrollTo::Offset(lines) => {
            let by = i64::from(lines) - i64::from(sh.vt.scrollbar().0);
            sh.vt
                .scroll(by.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32);
        }
    }
    sh.wheel_reset();
    sh.redraw();
    Ok(())
}

/// ⌘A: select everything (scrollback and screen). The text goes to the clipboard on ⌘C.
#[tauri::command]
pub fn term_select_all(tab: String) -> Result<(), String> {
    let sh = with_term(&tab)?;
    sh.vt.select_all();
    sh.redraw();
    Ok(())
}

/// ⇧⌘Y: select the output of the last finished command (OSC 133 C..D); again = the one
/// before. The text also goes to the clipboard. `false` = no marked output to select.
#[tauri::command]
pub fn term_select_output(tab: String) -> Result<bool, String> {
    let sh = with_term(&tab)?;
    let found = sh.vt.select_last_output();
    if found && let Some(text) = sh.vt.end_selection() {
        super::write_clipboard(&text);
    }
    sh.redraw();
    Ok(found)
}

/// ⌘K (Ghostty `clear_screen`): erase screen and scrollback, then `^L` so the shell redraws
/// its prompt at the top. On the alternate screen the program owns the display: no-op.
#[tauri::command]
pub fn term_clear(tab: String) -> Result<bool, String> {
    let sh = with_term(&tab)?;
    let cleared = sh.vt.clear_screen();
    if cleared {
        sh.write(b"\x0c");
        sh.redraw();
    }
    Ok(cleared)
}

/// Scroll to the previous (`up`) / next shell prompt (OSC 133). `false` = no prompt there.
#[tauri::command]
pub fn term_jump_prompt(tab: String, up: bool) -> Result<bool, String> {
    let sh = with_term(&tab)?;
    let moved = sh.vt.jump_to_prompt(up);
    sh.redraw();
    Ok(moved)
}

/// Click on the prompt line moves the cursor there (Ghostty `cursor-click-to-move`): the
/// delta from the cursor becomes arrow keys. `false` = the click is not on an editable
/// prompt (no OSC 133, a command is running, alternate screen) and is a plain click.
#[tauri::command]
pub fn term_click_move(tab: String, col: u16, row: u16) -> Result<bool, String> {
    let sh = with_term(&tab)?;
    let Some((dx, dy)) = sh.vt.click_to_move(col as usize, row as i32) else {
        return Ok(false);
    };
    let bytes = input::cursor_moves(dx, dy, sh.vt.mode());
    if bytes.is_empty() {
        return Ok(false);
    }
    sh.write(&bytes);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Contract: `apps/desktop/src/lib/term-line-edit.json` is what the xterm.js terminal sends on macOS; the native
    // encoder must send the same bytes for the same chords.
    #[test]
    fn line_editing_table_matches_the_xterm_terminal() {
        #[derive(serde::Deserialize)]
        struct Row {
            key: String,
            meta: bool,
            alt: bool,
            send: String,
        }
        let rows: Vec<Row> = serde_json::from_str(include_str!(
            "../../../../apps/desktop/src/lib/term-line-edit.json"
        ))
        .unwrap();
        for r in rows {
            let mods = input::Mods {
                meta: r.meta,
                alt: r.alt,
                ..Default::default()
            };
            assert_eq!(
                input::key(&r.key, mods, Default::default()),
                Some(r.send.into_bytes()),
                "{}",
                r.key
            );
        }
    }
}
