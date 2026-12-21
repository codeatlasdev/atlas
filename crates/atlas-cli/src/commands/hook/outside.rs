//! The agent guard for a Claude Code or Codex session that no repository hook covers.
//!
//! A repo with an agent guard (its primary checkout has `scripts/lib/agent-guard/decide.ts` and
//! `scripts/agent-guard.ts`) registers it as a project hook, which the harness runs only for a session started in that
//! project. A session started in `/tmp` (the disk cleanup that removed 29 worktrees in use) is guarded by nobody. The
//! user-level `PreToolUse` hook `atlas setup` writes (this one) closes that: it finds the guarded repos a `Bash` call
//! touches (path words, `-C` / `--work-tree` / `--git-dir` / `GIT_DIR=` values, the children of a glob's directory, and,
//! for a call that deletes or moves, the checkouts below a directory) and asks each repo's own
//! `bun scripts/agent-guard.ts hook` with the payload as it came. Exit 2 is its refusal and stderr its message. Mirrors the
//! omp loader in `setup/atlas_hook.ts`; any failure to ask (no `bun`, a guard that crashes, a timeout) is no opinion.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::Harness;

const GUARD_DIR: &str = "scripts/lib/agent-guard";
const GUARD_ENTRY: &str = "scripts/agent-guard.ts";
const MAX_WORDS: usize = 64;
/// Directory entries looked at below a glob's directory or a deleted directory, and how many levels down.
const MAX_SCANNED: usize = 3000;
const SCAN_DEPTH: usize = 2;
/// The harnesses give a hook 10 s (`hooks_json::TIMEOUT_SECS`); the guard has less.
const ASK_TIMEOUT: Duration = Duration::from_secs(8);
/// Words of a command that can delete, move or rewrite files: only then are the checkouts below a directory searched.
const MUTATING: &[&str] = &[
    "rm", "rmdir", "unlink", "trash", "find", "xargs", "parallel", "chmod", "chown", "mv",
    "remove", "prune", "rmtree", "rimraf", "delete", "-delete",
];

/// The refusal of a repo's guard for this `Bash` call, or `None`. `raw` is the hook payload as the harness sent it.
pub(super) fn refusal(harness: Harness, raw: &str, input: &Value, cwd: &Path) -> Option<String> {
    if input.get("tool_name").and_then(Value::as_str) != Some("Bash") {
        return None;
    }
    let command = input.get("tool_input")?.get("command")?.as_str()?;
    if covered(harness, cwd) {
        return None;
    }
    guarded_repos(command, cwd, &atlas_core::paths::home_dir())
        .into_iter()
        .find_map(|primary| ask(&primary, raw))
}

/// Does the session's own project hook already run the guard? Claude Code reads `<cwd>/.claude/settings.json`, Codex the
/// `.codex/hooks.json` of the checkout it runs in: one decision, never two.
fn covered(harness: Harness, cwd: &Path) -> bool {
    let file = match harness {
        Harness::ClaudeCode => cwd.join(".claude/settings.json"),
        Harness::Codex => match checkout_of(cwd) {
            Some(top) => top.join(".codex/hooks.json"),
            None => return false,
        },
    };
    std::fs::read_to_string(file).is_ok_and(|t| t.contains("agent-guard.ts"))
}

/// The top of the git checkout containing `dir`.
fn checkout_of(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The primary checkout of the repo whose checkout contains `dir`, when it carries the guard.
fn guarded_primary(dir: &Path) -> Option<PathBuf> {
    let top = checkout_of(dir)?;
    let dot_git = top.join(".git");
    let primary = if dot_git.is_dir() {
        top
    } else {
        // A linked worktree: `gitdir: <primary>/.git/worktrees/<name>`.
        let text = std::fs::read_to_string(&dot_git).ok()?;
        let gitdir = PathBuf::from(text.lines().find_map(|l| l.strip_prefix("gitdir:"))?.trim());
        let gitdir = if gitdir.is_absolute() {
            gitdir
        } else {
            top.join(gitdir)
        };
        // <primary>/.git/worktrees/<name>
        gitdir.parent()?.parent()?.parent()?.to_path_buf()
    };
    (primary.join(GUARD_DIR).join("decide.ts").is_file() && primary.join(GUARD_ENTRY).is_file())
        .then_some(primary)
}

/// Words of `command` that can name a path, and the values of the flags that choose a checkout.
fn path_words(command: &str) -> Vec<String> {
    let seps = |c: char| c.is_whitespace() || "\"'`;&|()<>,".contains(c);
    let toks: Vec<&str> = command.split(seps).filter(|t| !t.is_empty()).collect();
    let mut out = BTreeSet::new();
    let mut i = 0;
    while i < toks.len() {
        let t = toks[i];
        let pathy = t == "~"
            || t.starts_with("~/")
            || t.starts_with('/')
            || t.starts_with("./")
            || t.starts_with("../")
            || (t.contains('/') && !t.starts_with('-') && !t.contains("://"));
        if pathy && t.len() <= 1024 {
            out.insert(t.to_string());
        }
        if (t == "-C" || t == "--work-tree" || t == "--git-dir")
            && let Some(v) = toks.get(i + 1)
        {
            out.insert((*v).to_string());
        }
        for flag in ["--work-tree=", "--git-dir=", "GIT_DIR=", "GIT_WORK_TREE="] {
            if let Some(v) = t.strip_prefix(flag).filter(|v| !v.is_empty()) {
                out.insert(v.to_string());
            }
        }
        i += 1;
    }
    out.into_iter().collect()
}

fn expand(word: &str, cwd: &Path, home: &Path) -> PathBuf {
    let p = match word {
        "~" => home.to_path_buf(),
        w => w
            .strip_prefix("~/")
            .map_or_else(|| PathBuf::from(w), |rest| home.join(rest)),
    };
    let joined = if p.is_absolute() { p } else { cwd.join(p) };
    // Lexical `..` and `.`: the path need not exist yet.
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

fn guarded_below(dir: &Path, found: &mut BTreeSet<PathBuf>, left: &mut usize, depth: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let name = e.file_name();
        if name == "node_modules" || name == ".git" {
            continue;
        }
        let child = e.path();
        if child.join(".git").exists() {
            found.extend(guarded_primary(&child));
        } else if depth < SCAN_DEPTH && e.file_type().is_ok_and(|t| t.is_dir()) {
            guarded_below(&child, found, left, depth + 1);
        }
    }
}

/// The primary checkouts of the guarded repos `command` touches.
pub(super) fn guarded_repos(command: &str, cwd: &Path, home: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut left = MAX_SCANNED;
    let scan = command
        .split(|c: char| c.is_whitespace() || ";&|()".contains(c))
        .any(|w| MUTATING.contains(&w));
    for word in path_words(command).into_iter().take(MAX_WORDS) {
        let glob = word.find(['*', '?', '[', '{']);
        let literal = glob.map_or(word.as_str(), |i| &word[..i]);
        // A glob stands for its directory's children: `~/Projetos/x/atlas-wt-*` names every checkout there.
        let target = match glob {
            Some(_) if literal.ends_with('/') => literal.to_string(),
            Some(_) => Path::new(literal)
                .parent()
                .map_or(String::new(), |p| p.to_string_lossy().into_owned()),
            None => literal.to_string(),
        };
        let dir = expand(&target, cwd, home);
        if !dir.exists() {
            continue;
        }
        found.extend(guarded_primary(&dir));
        if (glob.is_some() || scan) && dir.is_dir() {
            guarded_below(&dir, &mut found, &mut left, 1);
        }
    }
    found
}

/// Run `bun <primary>/scripts/agent-guard.ts hook` on the payload: its message when it refuses (exit 2).
fn ask(primary: &Path, raw: &str) -> Option<String> {
    let mut child = Command::new("bun")
        .arg(primary.join(GUARD_ENTRY))
        .arg("hook")
        .current_dir(primary)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(raw.as_bytes()).ok()?;
    let started = Instant::now();
    let status = loop {
        match child.try_wait().ok()? {
            Some(s) => break s,
            None if started.elapsed() > ASK_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(Duration::from_millis(20)),
        }
    };
    if status.code() != Some(2) {
        return None;
    }
    let mut err = String::new();
    std::io::Read::read_to_string(&mut child.stderr.take()?, &mut err).ok()?;
    let msg = err.trim();
    Some(if msg.is_empty() {
        "refused by the repository's agent guard".to_string()
    } else {
        msg.to_string()
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use serde_json::json;

    fn git(dir: &Path, args: &[&str]) {
        let o = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.email=a@b", "-c", "user.name=n"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    /// A guarded repo (its guard entry is a stub that refuses `rm -rf` and a forced worktree removal), a linked worktree of
    /// it, an unguarded repo and a session folder in no repo, all under one canonical temp dir.
    struct Fx {
        _tmp: tempfile::TempDir,
        repo: PathBuf,
        sibling: PathBuf,
        plain: PathBuf,
        outside: PathBuf,
    }

    fn fx() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (repo, plain, outside) = (
            root.join("work/shop"),
            root.join("work/plain"),
            root.join("elsewhere"),
        );
        for (dir, guarded) in [(&repo, true), (&plain, false)] {
            std::fs::create_dir_all(dir).unwrap();
            git(dir, &["init", "-q", "-b", "main", "."]);
            if guarded {
                std::fs::create_dir_all(dir.join(GUARD_DIR)).unwrap();
                std::fs::write(dir.join(GUARD_DIR).join("decide.ts"), "").unwrap();
                std::fs::write(
                    dir.join(GUARD_ENTRY),
                    r#"const text = await Bun.stdin.text();
if (/rm -rf|worktree remove --force/.test(text)) { console.error("STUB-GUARD refused: that deletes a checkout somebody uses"); process.exit(2); }
"#,
                )
                .unwrap();
            }
            std::fs::write(dir.join("f.txt"), "x\n").unwrap();
            git(dir, &["add", "."]);
            git(dir, &["commit", "-qm", "base"]);
        }
        std::fs::create_dir_all(&outside).unwrap();
        let sibling = root.join("work/shop-wt-feature");
        git(
            &repo,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "feature",
                sibling.to_str().unwrap(),
            ],
        );
        Fx {
            _tmp: tmp,
            repo,
            sibling,
            plain,
            outside,
        }
    }

    fn call(harness: Harness, command: &str, cwd: &Path) -> Option<String> {
        let raw = json!({"tool_name": "Bash", "tool_input": {"command": command}, "cwd": cwd, "session_id": "s1"}).to_string();
        let input: Value = serde_json::from_str(&raw).unwrap();
        refusal(harness, &raw, &input, cwd)
    }

    fn has_bun() -> bool {
        Command::new("bun")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn the_guarded_repos_a_command_touches_are_found_from_outside() {
        let f = fx();
        let home = f.outside.clone();
        let repos = |c: &str| guarded_repos(c, &f.outside, &home);
        let want = BTreeSet::from([f.repo.clone()]);
        let work = f.repo.parent().unwrap().to_path_buf();
        for c in [
            format!(
                "git -C {} worktree remove --force {}",
                f.repo.display(),
                f.sibling.display()
            ),
            format!("rm -rf {}", f.sibling.display()),
            format!("rm -rf {}/shop-wt-*", work.display()),
            format!("rm -rf {}", work.display()),
            "rm -rf ../work/shop-wt-feature".to_string(),
            format!("GIT_DIR={}/.git git status", f.repo.display()),
        ] {
            assert_eq!(repos(&c), want, "{c}");
        }
        for c in [
            format!("rm -rf {}", f.plain.display()),
            format!("git -C {} status", f.plain.display()),
            "ls /tmp".to_string(),
        ] {
            assert!(repos(&c).is_empty(), "{c}");
        }
        // Reading a folder that holds checkouts does not search it (only a delete or a move does).
        assert!(repos(&format!("ls {}", work.display())).is_empty());
    }

    #[test]
    fn the_repos_own_guard_refuses_from_outside_and_a_covered_session_is_left_to_its_hook() {
        if !has_bun() {
            eprintln!("skipping: bun is not installed"); // i18n-ignore: test output
            return;
        }
        let f = fx();
        for h in [Harness::ClaudeCode, Harness::Codex] {
            let cmd = format!(
                "git -C {} worktree remove --force {}",
                f.repo.display(),
                f.sibling.display()
            );
            let msg = call(h, &cmd, &f.outside).expect("refused");
            assert!(msg.contains("STUB-GUARD refused"), "{msg}");
            assert!(call(h, &format!("rm -rf {}", f.sibling.display()), &f.outside).is_some());
            assert!(
                call(
                    h,
                    &format!("git -C {} status", f.repo.display()),
                    &f.outside
                )
                .is_none()
            );
            assert!(call(h, &format!("rm -rf {}", f.plain.display()), &f.outside).is_none());
        }
        // The repo's own project hook covers a session started there: no second decision.
        std::fs::create_dir_all(f.repo.join(".claude")).unwrap();
        std::fs::write(
            f.repo.join(".claude/settings.json"),
            r#"{"hooks":{"x":"scripts/agent-guard.ts hook"}}"#,
        )
        .unwrap();
        std::fs::create_dir_all(f.repo.join(".codex")).unwrap();
        std::fs::write(
            f.repo.join(".codex/hooks.json"),
            r#"{"x":"scripts/agent-guard.ts hook"}"#,
        )
        .unwrap();
        let cmd = format!("rm -rf {}", f.sibling.display());
        assert!(call(Harness::ClaudeCode, &cmd, &f.repo).is_none());
        assert!(call(Harness::Codex, &cmd, &f.repo).is_none());
        // Claude reads `.claude` of the exact folder only: a subfolder is not covered.
        std::fs::create_dir_all(f.repo.join("docs")).unwrap();
        assert!(call(Harness::ClaudeCode, &cmd, &f.repo.join("docs")).is_some());
    }

    #[test]
    fn other_tools_and_missing_fields_are_no_opinion() {
        let f = fx();
        let cmd = format!("rm -rf {}", f.sibling.display());
        for input in [
            json!({"tool_name": "Write", "tool_input": {"command": cmd}}),
            json!({"tool_name": "Bash"}),
            json!({"tool_name": "Bash", "tool_input": {"command": 5}}),
        ] {
            assert!(refusal(Harness::ClaudeCode, &input.to_string(), &input, &f.outside).is_none());
        }
    }
}
