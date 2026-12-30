//! What `status`, `work`, `check`, `land` and `run` say in the same way: commands, times, sizes and paths.

use std::borrow::Cow;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use atlas_i18n::t;

/// A sentence of the core with `~` where it names the home folder.
pub fn at_home(said: &str) -> Cow<'_, str> {
    match dirs::home_dir().as_ref().and_then(|h| h.to_str()) {
        Some(home) if said.contains(home) => said.replace(&format!("{home}/"), "~/").into(),
        _ => said.into(),
    }
}

/// `path` as a person reads it.
pub fn path(path: &str) -> String {
    atlas_look::tilde(Path::new(path))
}

/// A command with `~` for the home folder in its unquoted paths: a shell expands it, so it still pastes.
pub fn command(command: &str) -> Cow<'_, str> {
    match dirs::home_dir().as_ref().and_then(|h| h.to_str()) {
        Some(home) => command.replace(&format!(" {home}/"), " ~/").into(),
        None => command.into(),
    }
}

/// `4.1 s`, `42 s`, `12 min`, `3 h`, `2 d`.
pub fn took(seconds: f64) -> String {
    match seconds {
        s if s < 9.95 => format!("{} s", crate::numfmt::fixed(atlas_i18n::lang(), s, 1)),
        s if s < 99.5 => format!("{s:.0} s"),
        s if s < 3570.0 => format!("{:.0} min", s / 60.0),
        s if s < 48.0 * 3600.0 => format!("{:.0} h", s / 3600.0),
        s => format!("{:.0} d", s / 86400.0),
    }
}

/// How long ago a Unix second was: `now`, `12 min`, `3 h`.
pub fn ago(since: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(since, |d| d.as_secs());
    match now.saturating_sub(since) {
        0..=59 => t!("cmd_status_now"),
        s @ 60..=3599 => format!("{} min", s / 60),
        s @ 3600..=172_799 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86400),
    }
}

/// `40 MB`, `1.2 GB`.
pub fn size(bytes: u64) -> String {
    match bytes >> 20 {
        mb if mb < 1024 => format!("{mb} MB"),
        mb => format!(
            "{} GB",
            crate::numfmt::fixed(atlas_i18n::lang(), mb as f64 / 1024.0, 1)
        ),
    }
}

/// `text` in at most `cells` cells, ended by `…` when it was longer.
pub fn cut(text: &str, cells: usize) -> String {
    let out = atlas_look::Out {
        width: cells.max(2),
        ..atlas_look::Out::plain()
    };
    out.fit(text)
}
