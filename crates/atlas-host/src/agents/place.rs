//! Where an agent works, read from the tool calls its hooks report (#1439): the file it edits, the folder its shell
//! command runs in. A read elsewhere is not a move; reading a sibling repository is everyday work.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

/// The absolute path a tool call changes or runs in, and whether only a shell command says so (then it moves the
/// agent between the checkouts of one repository only, see [`same_repo`]). `None`: the call does not say (a read, a
/// shell command in the session's own folder). `cwd` is the session's folder, for relative paths.
pub fn target(tool: &str, input: &Value, cwd: Option<&str>) -> Option<(PathBuf, bool)> {
    let text = |k: &str| input.get(k).and_then(Value::as_str);
    let (raw, shell) = match tool.to_ascii_lowercase().as_str() {
        "write" | "edit" | "multiedit" | "notebookedit" | "apply_patch" => {
            let raw = text("file_path")
                .or_else(|| text("notebook_path"))
                .or_else(|| text("path"))
                .map(str::to_string)
                .or_else(|| {
                    // A patch names its files in its own headers.
                    text("input")
                        .or_else(|| text("patch"))
                        .or_else(|| {
                            let command = input.get("command")?;
                            command
                                .as_str()
                                .or_else(|| command.as_array()?.last()?.as_str())
                        })
                        .and_then(patched_file)
                })?;
            (raw, false)
        }
        "bash" | "shell" | "exec_command" | "local_shell" | "unified_exec" => {
            let raw = text("cwd")
                .or_else(|| text("workdir"))
                .map(str::to_string)
                .or_else(|| {
                    let command = input.get("command").or_else(|| input.get("cmd"))?;
                    cd_target(
                        command
                            .as_str()
                            .or_else(|| command.as_array()?.last()?.as_str())?,
                    )
                })?;
            (raw, true)
        }
        _ => return None,
    };
    // `local://`, `ssh://`…: a harness's own addresses, not files of a checkout.
    if raw.contains("://") {
        return None;
    }
    let path = match raw.strip_prefix("~/") {
        Some(rest) => dirs::home_dir()?.join(rest),
        None => PathBuf::from(&raw),
    };
    let path = if path.is_absolute() || raw.starts_with('/') {
        path
    } else {
        Path::new(cwd?).join(path)
    };
    Some((path, shell))
}

/// The first file a patch names: omp's `@@:open p` and `[p#TAG]`, Codex's `*** Update File: p`.
fn patched_file(patch: &str) -> Option<String> {
    patch.lines().find_map(|l| {
        let l = l.trim_end();
        l.strip_prefix("@@:open ")
            .or_else(|| l.strip_prefix("*** Update File: "))
            .or_else(|| l.strip_prefix("*** Add File: "))
            .or_else(|| {
                l.strip_prefix('[')?
                    .strip_suffix(']')?
                    .split_once('#')
                    .map(|p| p.0)
            })
            .map(str::to_string)
    })
}

/// The folder a script starts by entering (`cd dir && …`); none when only the shell could expand it.
fn cd_target(script: &str) -> Option<String> {
    let rest = script.trim_start().strip_prefix("cd ")?.trim_start();
    let dir = match rest.chars().next()? {
        q @ ('"' | '\'') => rest[1..].split_once(q)?.0,
        _ => rest.split([' ', ';', '&', '|', '\n', ')']).next()?,
    };
    (!dir.is_empty() && !dir.starts_with('-') && !dir.contains(['$', '`', '*']))
        .then(|| dir.to_string())
}

/// `.` and `..` resolved by name: the file may not exist yet.
fn clean(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// The git checkout (worktree root) holding `path`, which need not exist yet. A submodule belongs to the checkout
/// around it, and a repository at the home folder (dotfiles) is not a place an agent works in.
pub fn checkout(path: &Path) -> Option<PathBuf> {
    let path = clean(path);
    let home = dirs::home_dir();
    path.ancestors()
        .find(|dir| {
            let git = dir.join(".git");
            // tree-access: a checkout of an agent the owner runs (a crewmate's hook names no folder: hook_auth::scrub)
            git.is_dir() || std::fs::read_to_string(git).is_ok_and(|s| !s.contains("/modules/"))
        })
        .filter(|dir| home.as_deref() != Some(*dir))
        .map(Path::to_path_buf)
}

/// The git directory of the checkout at `root`: its `.git`, or for a linked worktree the one that file names.
fn git_dir(root: &Path) -> Option<PathBuf> {
    let git = root.join(".git");
    // tree-access: a checkout of an agent the owner runs (a crewmate's hook names no folder: hook_auth::scrub)
    if git.is_dir() {
        return Some(git);
    }
    // tree-access: a checkout of an agent the owner runs (a crewmate's hook names no folder: hook_auth::scrub)
    let link = std::fs::read_to_string(git).ok()?;
    Some(root.join(link.trim().strip_prefix("gitdir:")?.trim()))
}

/// The git directory a checkout shares with the other worktrees of its repository.
fn common_dir(root: &Path) -> Option<PathBuf> {
    let dir = git_dir(root)?;
    let common: &Path = if dir == root.join(".git") {
        &dir
    } else {
        // `<common>/worktrees/<name>`
        dir.parent()?.parent()?
    };
    // tree-access: a checkout of an agent the owner runs (a crewmate's hook names no folder: hook_auth::scrub)
    common.canonicalize().ok()
}

/// The main checkout of the repository `root` is a checkout of; `root` itself for the main one.
pub(super) fn main_checkout(root: &Path) -> Option<PathBuf> {
    let common = common_dir(root)?;
    let main = common.parent()?;
    // tree-access: a checkout of an agent the owner runs (a crewmate's hook names no folder: hook_auth::scrub)
    match root.canonicalize() {
        Ok(r) if r == main => Some(root.to_path_buf()),
        _ => Some(main.to_path_buf()),
    }
}

/// The branch checked out at `root`, read from its `HEAD`; none while detached or outside a repository.
pub fn branch(root: &Path) -> Option<String> {
    // tree-access: a checkout of an agent the owner runs (a crewmate's hook names no folder: hook_auth::scrub)
    let head = std::fs::read_to_string(git_dir(root)?.join("HEAD")).ok()?;
    head.trim()
        .strip_prefix("ref: refs/heads/")
        .map(str::to_string)
}

/// Two checkouts of one repository.
pub fn same_repo(a: &Path, b: &Path) -> bool {
    common_dir(a).is_some_and(|d| Some(d) == common_dir(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(tool: &str, input: Value) -> Option<String> {
        target(tool, &input, Some("/code/shop"))
            .map(|(p, _)| p.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn edits_name_the_file_in_every_harness_shape() {
        // omp write / Claude Edit / Claude NotebookEdit
        let fix = Some("/code/shop-fix/a.rs".to_string());
        assert_eq!(at("write", json!({"path": "/code/shop-fix/a.rs"})), fix);
        assert_eq!(at("Edit", json!({"file_path": "/code/shop-fix/a.rs"})), fix);
        assert_eq!(
            at(
                "NotebookEdit",
                json!({"notebook_path": "/code/shop-fix/a.rs"})
            ),
            fix
        );
        // omp edit: the patch carries the path in its own headers; Codex apply_patch likewise.
        for patch in [
            "@@:open /code/shop-fix/a.rs\n@@:find\nx\n",
            "[/code/shop-fix/a.rs#1A2B]\nSWAP 1.=1:\n+x\n",
            "*** Begin Patch\n*** Update File: /code/shop-fix/a.rs\n",
        ] {
            assert_eq!(at("edit", json!({"input": patch})), fix, "{patch}");
            assert_eq!(
                at("apply_patch", json!({"command": ["apply_patch", patch]})),
                fix,
                "{patch}"
            );
        }
        // Codex hands the patch over as `command`, a string.
        let patch = "*** Begin Patch\n*** Add File: /code/shop-fix/a.rs\n";
        assert_eq!(at("apply_patch", json!({"command": patch})), fix);
        assert_eq!(
            at("write", json!({"path": "../shop-fix/a.rs"})).as_deref(),
            Some("/code/shop/../shop-fix/a.rs")
        );
    }

    #[test]
    fn a_shell_command_says_where_it_runs() {
        let fix = Some("/code/shop-fix".to_string());
        assert_eq!(
            at("bash", json!({"command": "ls", "cwd": "/code/shop-fix"})),
            fix
        );
        assert_eq!(
            at(
                "shell",
                json!({"command": ["ls"], "workdir": "/code/shop-fix"})
            ),
            fix
        );
        assert_eq!(
            at("Bash", json!({"command": "cd /code/shop-fix && bun test"})),
            fix
        );
        assert_eq!(
            at("Bash", json!({"command": "cd '/code/shop-fix'; bun test"})),
            fix
        );
        assert_eq!(
            at(
                "shell",
                json!({"command": ["bash", "-lc", "cd /code/shop-fix\nls"]})
            ),
            fix
        );
    }

    #[test]
    fn reads_and_plain_commands_are_not_a_move() {
        assert_eq!(at("read", json!({"path": "/code/other/a.rs"})), None);
        assert_eq!(at("grep", json!({"path": "/code/other"})), None);
        assert_eq!(
            at("bash", json!({"command": "git -C /code/shop-fix log"})),
            None
        );
        assert_eq!(at("bash", json!({"command": "ls /code/other"})), None);
        // A folder only the shell can expand is not guessed.
        assert_eq!(at("bash", json!({"command": "cd $WT && ls"})), None);
        assert_eq!(at("bash", json!({"command": "cd - && ls"})), None);
        // omp's internal URLs are not files of a checkout.
        assert_eq!(at("write", json!({"path": "local://notes.md"})), None);
    }

    #[test]
    fn worktrees_of_one_repository_are_told_from_other_repositories() {
        let t = tempfile::tempdir().unwrap();
        let (repo, linked, other) = (
            t.path().join("repo"),
            t.path().join("linked"),
            t.path().join("other"),
        );
        std::fs::create_dir_all(repo.join(".git/worktrees/linked")).unwrap();
        std::fs::create_dir_all(other.join(".git")).unwrap();
        std::fs::create_dir_all(&linked).unwrap();
        let gitdir = repo.join(".git/worktrees/linked");
        std::fs::write(linked.join(".git"), format!("gitdir: {}", gitdir.display())).unwrap();
        std::fs::write(repo.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(gitdir.join("HEAD"), "ref: refs/heads/fix/login\n").unwrap();
        assert_eq!(branch(&repo).as_deref(), Some("main"));
        assert_eq!(branch(&linked).as_deref(), Some("fix/login"));
        std::fs::write(
            gitdir.join("HEAD"),
            "0123456789012345678901234567890123456789\n",
        )
        .unwrap();
        assert_eq!(branch(&linked), None);
        assert!(same_repo(&repo, &linked));
        assert!(!same_repo(&repo, &other));
    }

    #[test]
    fn the_checkout_is_the_folder_holding_dot_git() {
        let t = tempfile::tempdir().unwrap();
        let repo = t.path().join("repo");
        let linked = t.path().join("linked");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::write(linked.join(".git"), "gitdir: elsewhere").unwrap();
        assert_eq!(checkout(&repo.join("src/new/file.rs")), Some(repo.clone()));
        assert_eq!(checkout(&linked), Some(linked.clone()));
        assert_eq!(checkout(&linked.join("../repo/src")), Some(repo.clone()));
        assert_eq!(checkout(&t.path().join("scratch.txt")), None);
        let sub = repo.join("vendor/lib");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join(".git"), "gitdir: ../../.git/modules/vendor/lib").unwrap();
        assert_eq!(checkout(&sub.join("a.rs")), Some(repo.clone()));
    }
}
