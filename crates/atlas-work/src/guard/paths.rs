//! Where a path really lands (symlinks before `..`, as the kernel walks it).

use std::ffi::OsString;
use std::path::{Component, Path, PathBuf};

fn expand_home(p: &str, home: &Path) -> PathBuf {
    if p == "~" {
        return home.to_path_buf();
    }
    match p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")) {
        Some(rest) => home.join(rest),
        None => PathBuf::from(p),
    }
}

/// Does `p`, a word of a shell command, name its place by itself? `/tmp/x` does in Git Bash too, where Windows calls it
/// relative to the current drive (`is_absolute` wants a drive letter).
pub(super) fn rooted(p: &str) -> bool {
    Path::new(p).has_root()
}

/// Git Bash and Cygwin write Windows paths as `/c/Users/x`, `/cygdrive/c/x` and `/tmp/x`; Windows APIs read those as
/// "current drive, folder c". `None`: not one of those spellings.
pub fn from_msys(p: &str, temp: &str) -> Option<String> {
    let rest = p.strip_prefix("/cygdrive").unwrap_or(p);
    let mut chars = rest.strip_prefix('/')?.chars();
    match chars.next() {
        Some(drive) if drive.is_ascii_alphabetic() => {
            let tail = chars.as_str();
            if tail.is_empty() || tail.starts_with('/') {
                let tail = tail.trim_start_matches('/').replace('/', "\\");
                return Some(format!("{}:\\{tail}", drive.to_ascii_uppercase()));
            }
        }
        _ => {}
    }
    let tail = p.strip_prefix("/tmp")?;
    (tail.is_empty() || tail.starts_with('/')).then(|| {
        Path::new(temp)
            .join(tail.trim_start_matches('/'))
            .to_string_lossy()
            .into_owned()
    })
}

/// The canonical spelling of an existing path: Windows 8.3 names and letter case are what the OS says.
fn canon(p: PathBuf) -> PathBuf {
    atlas_core::paths::canonical(&p).unwrap_or(p)
}

fn parts(p: &Path) -> Vec<OsString> {
    p.components()
        .filter(|c| matches!(c, Component::Normal(_) | Component::ParentDir))
        .map(|c| c.as_os_str().to_os_string())
        .collect()
}

fn anchor(p: &Path) -> PathBuf {
    p.components()
        .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
        .collect()
}

/// Where `p` (relative to `cwd`) really lands: every symlink on the way is followed, so `link/..` goes to the link
/// target's parent, and a dangling symlink resolves to its target (a write through it creates the target). The tail that
/// does not exist yet is appended as given.
pub fn physical(p: &str, cwd: &Path, home: &Path) -> PathBuf {
    let msys = if cfg!(windows) {
        from_msys(p, &std::env::temp_dir().to_string_lossy())
    } else {
        None
    };
    let expanded = expand_home(msys.as_deref().unwrap_or(p), home);
    let mut cur = if expanded.is_absolute() {
        anchor(&expanded)
    } else {
        let base = if cwd.is_absolute() {
            cwd.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default()
        };
        physical(&base.to_string_lossy(), Path::new("/"), home)
    };
    let mut todo: std::collections::VecDeque<OsString> = parts(&expanded).into();
    let mut hops = 0;
    while let Some(c) = todo.pop_front() {
        hops += 1;
        if hops > 255 {
            break;
        }
        if c == ".." {
            cur.pop();
            continue;
        }
        let next = cur.join(&c);
        match std::fs::symlink_metadata(&next) {
            // Does not exist, so neither does anything below it: the rest is appended.
            Err(_) => {
                let mut out = canon(cur).join(&c);
                for d in todo {
                    if d == ".." {
                        out.pop();
                    } else {
                        out.push(d);
                    }
                }
                return out;
            }
            Ok(m) if m.file_type().is_symlink() => match std::fs::read_link(&next) {
                Ok(link) => {
                    let link = atlas_core::paths::normalize(&link);
                    if link.is_absolute() {
                        cur = anchor(&link);
                    }
                    for part in parts(&link).into_iter().rev() {
                        todo.push_front(part);
                    }
                }
                Err(_) => cur = next,
            },
            Ok(_) => cur = next,
        }
    }
    canon(cur)
}

/// The nearest directory at or above `p` that exists: a path about to be created has no checkout of its own yet.
pub(super) fn existing_dir(p: &Path) -> PathBuf {
    p.ancestors()
        .find(|a| a.is_dir())
        .unwrap_or(p)
        .to_path_buf()
}
