//! What the agent dock's right-click menu says and what a chosen item means (`dock.rs` pops it and acts on it).

use atlas_i18n::t_in;
use serde::Serialize;

use crate::dock::DockPrefs;

const MENU_OPEN: &str = "dock:open:";
const MENU_PIN: &str = "dock:pin:";
const MENU_MUTE: &str = "dock:mute:";
pub const MENU_SETTINGS: &str = "dock:settings";
const MENU_HIDE: &str = "dock:hide";

/// One entry of the dock's right-click menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MenuEntry {
    pub id: String,
    pub label: String,
}

/// The right-click menu of a face (`agent`: its key and name) or of the bar, in the language `tag`. The hotkey in the
/// hide label is written for this OS (`⌃⌥D` on macOS, `Ctrl+Alt+D` elsewhere) in the language's key names.
pub fn bar_menu(prefs: &DockPrefs, tag: &str, agent: Option<(&str, &str)>) -> Vec<MenuEntry> {
    let entry = |id: String, label: String| MenuEntry { id, label };
    let mut out = Vec::new();
    if let Some((key, name)) = agent {
        let listed = |list: &[String]| list.iter().any(|k| k == key);
        out.push(entry(format!("{MENU_OPEN}{key}"), name.to_string()));
        out.push(entry(
            format!("{MENU_PIN}{key}"),
            if listed(&prefs.pinned) {
                t_in!(tag, "native_tray_dock_unpin")
            } else {
                t_in!(tag, "native_tray_dock_pin")
            },
        ));
        out.push(entry(
            format!("{MENU_MUTE}{key}"),
            if listed(&prefs.muted) {
                t_in!(tag, "native_tray_dock_unmute")
            } else {
                t_in!(tag, "native_tray_dock_mute")
            },
        ));
    }
    out.push(entry(
        MENU_SETTINGS.into(),
        t_in!(tag, "native_tray_dock_settings"),
    ));
    let stroke = prefs.toggle.trim().to_lowercase();
    let hint = atlas_i18n::shortcut_for(&stroke, atlas_i18n::os(), tag);
    out.push(entry(
        MENU_HIDE.into(),
        if hint.is_empty() {
            t_in!(tag, "native_tray_dock_hide")
        } else {
            t_in!(tag, "native_tray_dock_hide_key", key = hint)
        },
    ));
    out
}

/// What a chosen menu item means.
#[derive(Debug, PartialEq, Eq)]
pub enum Choice<'a> {
    Open(&'a str),
    Pin(&'a str),
    Mute(&'a str),
    Settings,
    Hide,
}

pub fn choice(id: &str) -> Option<Choice<'_>> {
    match id {
        MENU_SETTINGS => Some(Choice::Settings),
        MENU_HIDE => Some(Choice::Hide),
        _ => id
            .strip_prefix(MENU_OPEN)
            .map(Choice::Open)
            .or_else(|| id.strip_prefix(MENU_PIN).map(Choice::Pin))
            .or_else(|| id.strip_prefix(MENU_MUTE).map(Choice::Mute)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Hide is always there (it is the way to be rid of the bar), and its label carries the hotkey that does the same.
    #[test]
    fn the_bar_menu_hides_the_dock_and_shows_its_hotkey() {
        let items = bar_menu(&DockPrefs::default(), "en", None);
        let hide = items.iter().find(|i| i.id == MENU_HIDE).expect("hide item");
        let key = atlas_i18n::shortcut_for("ctrl-alt-d", atlas_i18n::os(), "en").to_lowercase();
        assert_eq!(hide.label.to_lowercase(), format!("hide agent dock  {key}"));
        let none = DockPrefs {
            toggle: String::new(),
            ..DockPrefs::default()
        };
        let hide = bar_menu(&none, "en", None).pop().unwrap();
        assert_eq!(hide.label.to_lowercase(), "hide agent dock");
    }

    /// A face's menu names its agent, and says what pin and mute would do now.
    #[test]
    fn a_faces_menu_says_what_it_would_do_to_that_agent() {
        let prefs = DockPrefs {
            pinned: vec!["chat:a".into()],
            ..DockPrefs::default()
        };
        let labels: Vec<String> = bar_menu(&prefs, "en", Some(("chat:a", "Fix the cart")))
            .into_iter()
            .map(|i| i.label.to_lowercase())
            .collect();
        assert_eq!(labels[..3], ["fix the cart", "unpin", "mute"]);
    }

    /// The menu is built when it opens, from the language in force then.
    #[test]
    fn the_menu_is_in_the_language_asked_for() {
        let first = |tag| {
            bar_menu(&DockPrefs::default(), tag, None)[0]
                .label
                .to_lowercase()
        };
        assert_eq!(first("en"), "dock settings");
        assert_eq!(first("pt-BR"), "ajustes do dock");
    }

    /// An agent key holds `:` and `/`: it comes back whole from the item that was chosen.
    #[test]
    fn a_chosen_item_carries_its_agent() {
        let key = "crew:ssh:u@h/c1";
        let items = bar_menu(&DockPrefs::default(), "en", Some((key, "Nami")));
        assert_eq!(choice(&items[0].id), Some(Choice::Open(key)));
        assert_eq!(choice(&items[1].id), Some(Choice::Pin(key)));
        assert_eq!(choice(&items[2].id), Some(Choice::Mute(key)));
        assert_eq!(choice(&items[3].id), Some(Choice::Settings));
        assert_eq!(choice(&items[4].id), Some(Choice::Hide));
        assert_eq!(choice("dock:other"), None);
    }
}
