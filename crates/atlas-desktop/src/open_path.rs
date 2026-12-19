//! `atlas <path>` / `atlas-desktop <path>`: open a folder or file in the running app (or the one starting up).
//!
//! The page owns selection and editors, so the path travels as an [`OpenReq`]: queued in [`Pending`] (the page may not be
//! mounted yet on a cold start) and announced with `open://request`; the page drains the queue with `open_pending` once
//! its stores are loaded and again on every event.

use std::path::{Path, PathBuf};

use parking_lot::Mutex;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

/// One path to open: the absolute path as given (a folder or a file); the page resolves its project.
#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct OpenReq {
    pub path: String,
}

#[derive(Default)]
pub struct Pending(Mutex<Vec<OpenReq>>);

/// Invite links (`atlas://crew/join?...`, #1313) a launch or the system handed over, until the page has shown them: the
/// same cold-start problem as paths, so the same queue and event shape (`open://invite`).
#[derive(Default)]
pub struct Links(Mutex<Vec<String>>);

/// The scheme the app registers for invites (`bundle` Info.plist, the NSIS hook, the `.desktop` file).
const INVITE_PREFIX: &str = "atlas://crew/join";

/// Whether `arg` is a URL of the app's scheme: whatever it asks, it is no path.
fn is_atlas_url(arg: &str) -> bool {
    arg.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("atlas://"))
}

/// Whether `arg` is an invite link: the one thing of the app's scheme that is not a path.
pub fn is_invite_link(arg: &str) -> bool {
    let n = INVITE_PREFIX.len();
    arg.len() >= n
        && arg.is_char_boundary(n)
        && arg[..n].eq_ignore_ascii_case(INVITE_PREFIX)
        && matches!(arg.as_bytes().get(n), None | Some(b'?' | b'/' | b'#'))
}

/// The invite links of a launch's arguments.
pub fn links_from_argv(argv: &[String]) -> Vec<String> {
    argv.iter()
        .skip(1)
        .filter(|a| is_invite_link(a))
        .cloned()
        .collect()
}

/// The invite links among the URLs macOS hands the app (`RunEvent::Opened`).
#[cfg(any(target_os = "macos", test))]
pub fn links_from_urls(urls: &[tauri::Url]) -> Vec<String> {
    urls.iter()
        .map(tauri::Url::as_str)
        .filter(|u| is_invite_link(u))
        .map(str::to_string)
        .collect()
}

/// Queue invite `links`, tell the page, and bring the window forward.
pub fn open_links(app: &AppHandle, links: Vec<String>) {
    if links.is_empty() {
        return;
    }
    if let Some(p) = app.try_state::<Links>() {
        p.0.lock().extend(links);
    }
    let _ = app.emit("open://invite", ());
}

/// The invite links the page has not shown yet (drains the queue).
#[tauri::command]
pub fn invite_links_pending(pending: tauri::State<'_, Links>) -> Vec<String> {
    std::mem::take(&mut *pending.0.lock())
}

/// The paths a launch asked to open: every argv entry after the program name that is not a flag, made absolute
/// against `cwd` (a second launch runs in its own directory, not the running app's).
pub fn paths_from_argv(argv: &[String], cwd: &Path) -> Vec<OpenReq> {
    argv.iter()
        .skip(1)
        .filter(|a| !a.starts_with('-') && !a.is_empty() && !is_atlas_url(a))
        .map(|a| {
            // A file manager launching through `Exec=... %U` (the `.desktop` file, which also takes `atlas://` links) hands
            // file:// URLs, not paths.
            let from_url = a
                .starts_with("file://")
                .then(|| tauri::Url::parse(a).ok()?.to_file_path().ok())
                .flatten();
            let p = from_url.as_deref().unwrap_or_else(|| Path::new(a));
            let abs: PathBuf = if p.is_absolute() {
                p.to_path_buf()
            } else {
                cwd.join(p)
            };
            OpenReq {
                path: atlas_core::paths::normalize(&abs)
                    .to_string_lossy()
                    .into_owned(),
            }
        })
        .collect()
}

/// The paths of the `file://` URLs macOS hands the app when the user picks "Open With" (or drops a file on the Dock
/// icon): `RunEvent::Opened`. Other schemes are not ours to open. A folder arrives with a trailing slash
/// (`file:///n/Notes/`), which is dropped so it is the same path `atlas /n/Notes` queues.
// Its tests read real `file://` URLs, which only parse to paths on Unix; on Windows the function is unused.
#[cfg(any(target_os = "macos", all(test, unix)))]
pub fn paths_from_urls(urls: &[tauri::Url]) -> Vec<OpenReq> {
    urls.iter()
        .filter_map(|u| u.to_file_path().ok())
        .map(|p| OpenReq {
            path: atlas_core::paths::normalize(&p.components().collect::<PathBuf>())
                .to_string_lossy()
                .into_owned(),
        })
        .collect()
}

/// Queue `reqs`, tell the page, and bring the window forward.
pub fn open(app: &AppHandle, reqs: Vec<OpenReq>) {
    if reqs.is_empty() {
        return;
    }
    if let Some(p) = app.try_state::<Pending>() {
        p.0.lock().extend(reqs);
    }
    let _ = app.emit("open://request", ());
}

/// What the page has not opened yet (drains the queue).
#[tauri::command]
pub fn open_pending(pending: tauri::State<'_, Pending>) -> Vec<OpenReq> {
    std::mem::take(&mut *pending.0.lock())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn argv_paths_skip_the_program_and_flags_and_resolve_against_the_launch_dir() {
        let cwd = Path::new(if cfg!(windows) { "C:/work" } else { "/work" });
        let abs = if cfg!(windows) { "C:/p/app" } else { "/p/app" };
        let got = paths_from_argv(&argv(&["atlas-desktop", "--flag", "sub", abs, ""]), cwd);
        assert_eq!(got.len(), 2, "{got:?}");
        assert!(got[0].path.ends_with("work/sub"), "{}", got[0].path);
        assert_eq!(got[1].path, abs);
        assert!(paths_from_argv(&argv(&["atlas-desktop"]), cwd).is_empty());
    }

    // Finder hands the app percent-encoded `file://` URLs; a path with a space or an accent must arrive decoded, and a
    // URL that is not a file (a link some app sent) must not become a path.
    // `Exec=... %U` gives file:// URLs: they are the same paths.
    #[cfg(unix)]
    #[test]
    fn file_urls_in_argv_are_the_paths_they_name() {
        let got = paths_from_argv(
            &argv(&["atlas-desktop", "file:///n/My%20Notes/a.md"]),
            Path::new("/work"),
        );
        assert_eq!(got[0].path, "/n/My Notes/a.md");
    }

    // `atlas://crew/join?...` reaches the app as an argument (Windows, Linux) or a URL (macOS): it is an invite for the join
    // sheet, never a path to open, and no other scheme is mistaken for one.
    #[test]
    fn an_invite_link_is_not_a_path_and_other_schemes_are_not_invites() {
        let link = "atlas://crew/join?node=ab&invite=ABCDEFGHJKMNPQRS&v=1";
        let args = argv(&[
            "atlas-desktop",
            link,
            "/n/a.md",
            "atlas://logs/api",
            "ATLAS://CREW/JOIN?x=1",
        ]);
        assert_eq!(links_from_argv(&args), [link, "ATLAS://CREW/JOIN?x=1"]);
        let paths = paths_from_argv(&args, Path::new("/work"));
        assert_eq!(paths.len(), 1, "{paths:?}");
        assert!(paths[0].path.ends_with("a.md"));
        assert!(
            !is_invite_link("atlas://crew/joint?x=1"),
            "a longer word is not the invite path"
        );
        let urls = [link, "https://example.com/join", "file:///n/a.md"]
            .map(|u| tauri::Url::parse(u).unwrap());
        assert_eq!(links_from_urls(&urls), [link]);
    }

    #[cfg(unix)]
    #[test]
    fn opened_urls_become_decoded_paths_and_other_schemes_are_dropped() {
        let urls = [
            "file:///Users/m/My%20Notes/caf%C3%A9.md",
            "https://example.com/a.md",
            "file:///tmp/a/../b.txt",
        ]
        .map(|u| tauri::Url::parse(u).unwrap());
        let got = paths_from_urls(&urls);
        let paths: Vec<_> = got.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["/Users/m/My Notes/café.md", "/tmp/b.txt"]);
    }

    // "Open With" with several files selected, and a folder (Windows/Linux pass every path as an argument, macOS as a
    // URL each): all of them reach the queue, in order, as the page opens them one by one.
    #[test]
    fn several_files_and_a_folder_all_reach_the_queue_in_order() {
        let cwd = Path::new(if cfg!(windows) { "C:/work" } else { "/work" });
        let (a, dir, b) = if cfg!(windows) {
            ("C:/n/a.md", "C:/n/Notes folder", "C:/n/b file.txt")
        } else {
            ("/n/a.md", "/n/Notes folder", "/n/b file.txt")
        };
        let got = paths_from_argv(&argv(&["Atlas.exe", a, dir, b]), cwd);
        let paths: Vec<_> = got.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, [a, dir, b]);
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_url_and_several_file_urls_keep_their_order() {
        let urls = [
            "file:///n/a.md",
            "file:///n/Notes%20folder/",
            "file:///n/b.txt",
        ]
        .map(|u| tauri::Url::parse(u).unwrap());
        let got = paths_from_urls(&urls);
        let paths: Vec<_> = got.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(paths, ["/n/a.md", "/n/Notes folder", "/n/b.txt"]);
    }

    // A second launch ("Open With" while Atlas runs) is a new process with its own cwd: a relative path is made
    // absolute against THAT cwd, not the running app's, before it is forwarded to the window.
    #[test]
    fn a_second_launch_forwards_relative_paths_against_its_own_directory() {
        let cwd = Path::new(if cfg!(windows) { "C:/other" } else { "/other" });
        let got = paths_from_argv(&argv(&["atlas-desktop", "notes.md"]), cwd);
        assert!(got[0].path.ends_with("other/notes.md"), "{}", got[0].path);
    }
    #[test]
    fn a_launch_without_a_path_queues_nothing() {
        let p = Pending::default();
        assert!(p.0.lock().is_empty());
    }
}
