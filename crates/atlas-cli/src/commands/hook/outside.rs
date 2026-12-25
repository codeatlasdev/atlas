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
//!
//! Asking a guard RUNS the repo's code, so two conditions come first: the command can change something
//! ([`super::changes`]: a read never asks) and the repo is trusted ([`trusted`]). A skipped repo is said once per session,
//! as the hook's `systemMessage` (its stderr is discarded by the registered command).

use std::collections::BTreeSet;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::Harness;
use super::changes::changes;

const GUARD_DIR: &str = "scripts/lib/agent-guard";
const GUARD_ENTRY: &str = "scripts/agent-guard.ts";
const MAX_WORDS: usize = 64;
/// Directory entries looked at below a glob's directory or a deleted directory, and how many levels down.
const MAX_SCANNED: usize = 3000;
const SCAN_DEPTH: usize = 2;
/// The harnesses give a hook 10 s (`hooks_json::TIMEOUT_SECS`); the guard has less.
const ASK_TIMEOUT: Duration = Duration::from_secs(8);
/// Words of a command that deletes or moves: only then are the checkouts below a directory searched.
const DELETING: &[&str] = &[
    "rm", "rmdir", "unlink", "trash", "find", "xargs", "parallel", "chmod", "chown", "mv",
    "remove", "prune", "rmtree", "rimraf", "delete", "-delete",
];

/// What the user-level hook says about a `Bash` call from a session no repo hook covers.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Verdict {
    /// A repo's guard refused it: its message.
    pub refusal: Option<String>,
    /// Guarded repos that were skipped because nothing trusts them, to tell the user once per session.
    pub notice: Option<String>,
}

/// `raw` is the hook payload as the harness sent it; `notices` is where "already told" is remembered.
pub(super) fn decide(
    harness: Harness,
    raw: &str,
    input: &Value,
    cwd: &Path,
    notices: &Path,
) -> Verdict {
    let mut verdict = Verdict::default();
    let command = input
        .get("tool_input")
        .and_then(|i| i.get("command"))
        .and_then(Value::as_str);
    let Some(command) = command else {
        return verdict;
    };
    if input.get("tool_name").and_then(Value::as_str) != Some("Bash")
        || covered(harness, cwd)
        || !changes(command)
    {
        return verdict;
    }
    let session = input
        .get("session_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut skipped = Vec::new();
    for primary in guarded_repos(command, cwd, &atlas_core::paths::home_dir()) {
        if !trusted(&primary) {
            if first_time(notices, session, &primary) {
                skipped.push(format!(
                    "atlas: the agent guard of {0} was NOT run (this repository is not trusted to run code in your session), so this call is not checked. If it is yours: cd {0} && git config atlas.agentGuard true",
                    primary.display()
                ));
            }
        } else if verdict.refusal.is_none() {
            verdict.refusal = ask(&primary, raw);
        }
    }
    verdict.notice = (!skipped.is_empty()).then(|| skipped.join("\n"));
    verdict
}

/// Where "this session was told" is remembered: `atlas hook` is one process per call. The OS clears temp.
pub(super) fn notices_dir() -> PathBuf {
    std::env::temp_dir().join("atlas-hook-notices")
}

fn first_time(dir: &Path, session: &str, repo: &Path) -> bool {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    (session, repo).hash(&mut h);
    // A directory that cannot be written says it every time: never silent.
    let _ = std::fs::create_dir_all(dir);
    match std::fs::File::create_new(dir.join(format!("{:016x}", h.finish()))) {
        Ok(_) => true,
        Err(e) => e.kind() != std::io::ErrorKind::AlreadyExists,
    }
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

/// Trusted: the LOCAL git config of the primary checkout, which no clone carries, already runs the repo's own code
/// (`core.hooksPath` = scripts/git-hooks, as `scripts/setup.ts` sets it) or says so (`atlas.agentGuard` = true). Read
/// from that one file (`--file`, `--no-includes`): a global or included value does not count, and no other git command
/// runs in the repo before this answer (`status` and friends run `core.fsmonitor`).
fn trusted(primary: &Path) -> bool {
    [
        ("core.hooksPath", "scripts/git-hooks"),
        ("atlas.agentGuard", "true"),
    ]
    .iter()
    .any(|(key, value)| {
        Command::new("git")
            .args(["config", "--file"])
            .arg(primary.join(".git/config"))
            .args(["--no-includes", "--get", key])
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == *value)
    })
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
        .any(|w| DELETING.contains(&w));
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
        // A path that does not exist yet (a new file, an already deleted folder) belongs to its nearest existing folder's repo.
        let Some(at) = dir.ancestors().find(|a| a.exists()) else {
            continue;
        };
        found.extend(guarded_primary(at));
        if (glob.is_some() || scan) && at == dir && dir.is_dir() {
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

    /// A repo carrying a guard whose entry writes `<repo>/ran` when it runs, and refuses `rm -rf` and a forced worktree
    /// removal. Trusted by `core.hooksPath`, as `scripts/setup.ts` leaves a checkout.
    fn guarded(dir: &Path) {
        std::fs::create_dir_all(dir.join(GUARD_DIR)).unwrap();
        git(dir, &["init", "-q", "-b", "main", "."]);
        std::fs::write(dir.join(GUARD_DIR).join("decide.ts"), "").unwrap();
        std::fs::write(
            dir.join(GUARD_ENTRY),
            r#"import { writeFileSync } from "node:fs";
import { join } from "node:path";
writeFileSync(join(import.meta.dir, "../ran"), "x");
const text = JSON.parse(await Bun.stdin.text()).tool_input.command;
if (/rm -rf|worktree remove --force/.test(text)) { console.error("STUB-GUARD refused: that deletes a checkout somebody uses"); process.exit(2); }
"#,
        )
        .unwrap();
        std::fs::write(dir.join("f.txt"), "x\n").unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "-qm", "base"]);
        git(dir, &["config", "core.hooksPath", "scripts/git-hooks"]);
    }

    /// One temp dir: `work/trusted` (guarded), a linked worktree of it, and a session folder in no repo.
    struct Fx {
        _tmp: tempfile::TempDir,
        root: PathBuf,
        repo: PathBuf,
        sibling: PathBuf,
        outside: PathBuf,
    }

    fn fx() -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let (repo, outside, sibling) = (
            root.join("work/trusted"),
            root.join("elsewhere"),
            root.join("work/trusted-wt-x"),
        );
        guarded(&repo);
        std::fs::create_dir_all(&outside).unwrap();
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
            root,
            repo,
            sibling,
            outside,
        }
    }

    fn call(f: &Fx, harness: Harness, command: &str, cwd: &Path, session: &str) -> Verdict {
        let raw = json!({"tool_name": "Bash", "tool_input": {"command": command}, "cwd": cwd, "session_id": session}).to_string();
        let input: Value = serde_json::from_str(&raw).unwrap();
        decide(harness, &raw, &input, cwd, &f.root.join("notices"))
    }

    fn has_bun() -> bool {
        Command::new("bun")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    /// The table shared with the omp loader (`scripts/atlas-hook.test.ts`): which commands run a repo's guard, which
    /// repos are trusted to, and that a skipped one is said, once.
    #[test]
    fn the_cases_shared_with_the_omp_loader() {
        if !has_bun() {
            eprintln!("skipping: bun is not installed"); // i18n-ignore: test output
            return;
        }
        let table: Value = serde_json::from_str(
            &std::fs::read_to_string(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../testdata/guard-loader-cases.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let cases = table["cases"].as_array().unwrap();
        assert!(cases.len() > 30);
        let f = fx();
        for (i, c) in cases.iter().enumerate() {
            let name = c["name"].as_str().unwrap();
            let command = c["command"].as_str().unwrap();
            let kind = [
                "trusted",
                "opted",
                "untrusted",
                "global",
                "included",
                "elsehooks",
            ]
            .into_iter()
            .find(|k| command.contains(&format!("{{{k}}}")))
            .unwrap_or_else(|| panic!("{name}: no repo in the command"));
            let repo = f.root.join(format!("case/{i}/{kind}"));
            guarded(&repo);
            if kind != "trusted" {
                git(&repo, &["config", "--unset", "core.hooksPath"]);
            }
            match kind {
                "opted" => git(&repo, &["config", "atlas.agentGuard", "true"]),
                "elsehooks" => git(&repo, &["config", "core.hooksPath", "../scripts/git-hooks"]),
                "included" => {
                    std::fs::write(repo.join(".git/extra"), "[atlas]\n\tagentGuard = true\n")
                        .unwrap();
                    git(&repo, &["config", "include.path", "extra"]);
                }
                // The global file is not read at all (`--file`): nothing local is the whole case.
                _ => {}
            }
            let command = command.replace(&format!("{{{kind}}}"), repo.to_str().unwrap());
            let session = format!("case-{i}");
            let got = call(&f, Harness::ClaudeCode, &command, &f.outside, &session);
            assert_eq!(
                repo.join("ran").exists(),
                c["ran"].as_bool().unwrap(),
                "{name}: ran"
            );
            assert_eq!(
                got.refusal.is_some(),
                c["refused"].as_bool().unwrap(),
                "{name}: refused"
            );
            assert_eq!(
                got.notice.is_some(),
                c["warned"].as_bool().unwrap(),
                "{name}: warned"
            );
            if let Some(n) = got.notice {
                assert!(
                    n.contains("git config atlas.agentGuard true")
                        && n.contains(repo.to_str().unwrap()),
                    "{n}"
                );
                assert_eq!(
                    call(&f, Harness::ClaudeCode, &command, &f.outside, &session).notice,
                    None,
                    "{name}: once"
                );
            }
        }
    }

    #[test]
    fn the_guarded_repos_a_command_touches_are_found_from_outside() {
        let f = fx();
        let repos = |c: &str| guarded_repos(c, &f.outside, &f.outside);
        let want = BTreeSet::from([f.repo.clone()]);
        let work = f.repo.parent().unwrap().to_path_buf();
        for c in [
            format!(
                "git -C {} worktree remove --force {}",
                f.repo.display(),
                f.sibling.display()
            ),
            format!("rm -rf {}", f.sibling.display()),
            format!("rm -rf {}/trusted-wt-*", work.display()),
            format!("rm -rf {}", work.display()),
            "rm -rf ../work/trusted-wt-x".to_string(),
            format!("GIT_DIR={}/.git git checkout .", f.repo.display()),
        ] {
            assert_eq!(repos(&c), want, "{c}");
        }
        assert!(repos("rm -rf /tmp/nothing-guarded-here").is_empty());
        // Reading a folder that holds checkouts does not search it (only a delete or a move does).
        assert!(repos(&format!("ls {}", work.display())).is_empty());
    }

    #[test]
    fn a_covered_session_is_left_to_its_project_hook() {
        if !has_bun() {
            eprintln!("skipping: bun is not installed"); // i18n-ignore: test output
            return;
        }
        let f = fx();
        let cmd = format!("rm -rf {}", f.sibling.display());
        for h in [Harness::ClaudeCode, Harness::Codex] {
            let msg = call(&f, h, &cmd, &f.outside, "s").refusal.expect("refused");
            assert!(msg.contains("STUB-GUARD refused"), "{msg}");
        }
        for file in [".claude/settings.json", ".codex/hooks.json"] {
            std::fs::create_dir_all(f.repo.join(file).parent().unwrap()).unwrap();
            std::fs::write(f.repo.join(file), r#"{"x":"scripts/agent-guard.ts hook"}"#).unwrap();
        }
        assert_eq!(
            call(&f, Harness::ClaudeCode, &cmd, &f.repo, "s"),
            Verdict::default()
        );
        assert_eq!(
            call(&f, Harness::Codex, &cmd, &f.repo, "s"),
            Verdict::default()
        );
        // Claude reads `.claude` of the exact folder only: a subfolder is not covered.
        std::fs::create_dir_all(f.repo.join("docs")).unwrap();
        assert!(
            call(&f, Harness::ClaudeCode, &cmd, &f.repo.join("docs"), "s")
                .refusal
                .is_some()
        );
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
            let got = decide(
                Harness::ClaudeCode,
                &input.to_string(),
                &input,
                &f.outside,
                &f.root.join("notices"),
            );
            assert_eq!(got, Verdict::default());
        }
    }
}
