//! The git of a landing: the repository as the caller sees it, and the worktree the landing merges in (never the
//! author's).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use atlas_config::LandConfig;
use atlas_core::sys::CommandExt;

use super::{Step, Target, conflict_stop, stop};
use crate::check::git;

/// The lock reason of a landing worktree: what tells ours from anybody else's.
const OWNER: &str = "owner=app:atlas-land";

pub(crate) struct Repo {
    /// The top of the caller's worktree.
    pub top: PathBuf,
    pub common_dir: PathBuf,
    /// Where the caller's project is inside the repository ("" or `sub/`).
    pub prefix: String,
    pub env: Vec<(String, String)>,
}

impl Repo {
    pub(crate) fn open(cwd: &Path, env: &[(String, String)]) -> Step<Self> {
        let not = |e: String| stop("land.not_a_repository", e, None);
        let line = |args: &[&str]| git::run(cwd, args, None).map(|s| s.trim_end().to_string());
        let top = PathBuf::from(line(&["rev-parse", "--show-toplevel"]).map_err(not)?);
        let common = cwd.join(line(&["rev-parse", "--git-common-dir"]).map_err(not)?);
        let root = atlas_core::project_root::resolve(cwd);
        let prefix = git::run(&root, &["rev-parse", "--show-prefix"], None)
            .map_err(not)?
            .trim_end()
            .to_string();
        let repo = Self {
            top,
            common_dir: common,
            prefix,
            env: env.to_vec(),
        };
        if repo.git(&["remote", "get-url", "origin"]).is_err() {
            return Err(stop(
                "land.no_remote",
                "there is no remote 'origin' to land on",
                Some("git remote add origin <url>".into()),
            ));
        }
        Ok(repo)
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<String, String> {
        git::run(&self.top, args, None).map(|s| s.trim_end().to_string())
    }

    pub(crate) fn fetch(&self) -> Step<()> {
        // The board of the repository comes on the same fetch.
        let board = format!("remote.origin.fetch={}", crate::board::FETCH_REFSPEC);
        self.git(&["-c", &board, "fetch", "--quiet", "--prune", "origin"])
            .map_err(|e| {
                stop(
                    "land.fetch",
                    format!("git fetch origin: {e}"),
                    Some("git fetch origin".into()),
                )
            })?;
        crate::board::fetched(&self.top);
        Ok(())
    }

    /// Refuses while somebody holds the repository, as of the last fetch.
    pub(crate) fn held(&self) -> Step<()> {
        let board = crate::board::read(&self.top)
            .map_err(|e| stop("land.board_unreadable", e, Some("atlas update".into())))?;
        let Some(hold) = board.hold(crate::board::now()) else {
            return Ok(());
        };
        Err(stop(
            "land.held",
            format!(
                "{} holds the repository until {}: {}",
                hold.by.who(),
                crate::board::date(hold.until.unwrap_or_default()),
                hold.why
            ),
            Some("atlas work release".into()),
        ))
    }

    pub(crate) fn commit(&self, rev: &str) -> Option<String> {
        self.git(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ])
        .ok()
    }

    pub(crate) fn is_ancestor(&self, a: &str, b: &str) -> bool {
        self.git(&["merge-base", "--is-ancestor", a, b]).is_ok()
    }

    pub(crate) fn current_branch(&self) -> Step<String> {
        let branch = self
            .git(&["symbolic-ref", "--quiet", "--short", "HEAD"])
            .map_err(|_| {
                stop(
                    "land.detached",
                    "HEAD is detached: name the branch",
                    Some("atlas work land <branch>".into()),
                )
            })?;
        if self.default_base().is_ok_and(|b| b == branch) {
            return Err(stop(
                "land.on_base",
                format!("'{branch}' is the base: name the branch to land"),
                Some("atlas work land --list".into()),
            ));
        }
        Ok(branch)
    }

    pub(crate) fn default_base(&self) -> Step<String> {
        if let Ok(head) = self.git(&[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ]) && let Some(name) = head.strip_prefix("origin/")
        {
            return Ok(name.to_string());
        }
        ["main", "master"]
            .into_iter()
            .find(|b| self.commit(&format!("origin/{b}")).is_some())
            .map(str::to_string)
            .ok_or_else(|| {
                stop(
                    "land.no_base",
                    "origin has no main or master",
                    Some("git remote set-head origin --auto".into()),
                )
            })
    }

    /// The worktree that has `branch` checked out.
    pub(crate) fn worktree_of(&self, branch: &str) -> Option<PathBuf> {
        let list = self.git(&["worktree", "list", "--porcelain"]).ok()?;
        let wanted = format!("branch refs/heads/{branch}");
        list.split("\n\n")
            .find(|block| block.lines().any(|l| l == wanted))
            .and_then(|block| block.lines().find_map(|l| l.strip_prefix("worktree ")))
            .map(PathBuf::from)
    }

    /// The commit to land: the local branch or the pushed one, whichever contains the other. Work that is not
    /// committed would be left behind without a word, so it refuses.
    pub(crate) fn source(&self, branch: &str) -> Step<String> {
        if let Some(dir) = self.worktree_of(branch)
            && git::run(&dir, &["status", "--porcelain"], None).is_ok_and(|s| !s.trim().is_empty())
        {
            return Err(stop(
                "land.dirty",
                format!("'{branch}' has uncommitted changes in {}", dir.display()),
                Some(format!(
                    "git -C {} status",
                    atlas_core::heavy::sh_quote(&dir.to_string_lossy())
                )),
            ));
        }
        let local = self.commit(&format!("refs/heads/{branch}"));
        let remote = self.commit(&format!("refs/remotes/origin/{branch}"));
        match (local, remote) {
            (Some(l), Some(r)) if self.is_ancestor(&r, &l) => Ok(l),
            (Some(l), Some(r)) if self.is_ancestor(&l, &r) => Ok(r),
            (Some(_), Some(_)) => Err(stop(
                "land.diverged",
                format!("'{branch}' and origin/{branch} have diverged"),
                Some(format!(
                    "git pull --no-rebase origin {}",
                    atlas_core::heavy::sh_quote(branch)
                )),
            )),
            (Some(one), None) | (None, Some(one)) => Ok(one),
            (None, None) => Err(stop(
                "land.no_branch",
                format!("there is no branch '{branch}'"),
                None,
            )),
        }
    }

    /// `land:` as the base has it: the change being landed does not get to choose.
    pub(crate) fn land_config(&self, base: &str) -> Step<LandConfig> {
        let path = format!("{base}:{}atlas.yaml", self.prefix);
        let Ok(yaml) = self.git(&["show", &path]) else {
            return Ok(LandConfig::default());
        };
        let bad = |m: String| stop("land.bad_config", m, Some("atlas config check".into()));
        let config = atlas_config::land_of(&yaml).map_err(|e| bad(format!("{e:#}")))?;
        match atlas_config::land_problems(&config).first() {
            Some(p) => Err(bad(format!("{}: {}", p.path, p.message))),
            None => Ok(config),
        }
    }

    /// The files by which `base..head` edits how it is checked: atlas.yaml when its `affected:` differs, and the
    /// files `affected.command` names, before or after.
    pub(crate) fn edits_checks(&self, base: &str, head: &str) -> Step<Vec<String>> {
        let changed = self
            .git(&["diff", "--name-only", "--no-renames", base, head])
            .map_err(|e| stop("land.git", e, None))?;
        let yaml = format!("{}atlas.yaml", self.prefix);
        let block = |rev: &str| -> Option<serde_norway::Value> {
            let text = self.git(&["show", &format!("{rev}:{yaml}")]).ok()?;
            serde_norway::from_str::<serde_norway::Value>(&text)
                .ok()?
                .get("affected")
                .cloned()
        };
        let (before, after) = (block(base), block(head));
        let named: BTreeSet<String> = [&before, &after]
            .into_iter()
            .filter_map(|b| b.as_ref()?.get("command")?.as_str())
            .flat_map(str::split_whitespace)
            .map(|word| {
                let word = word.trim_matches(['"', '\'']);
                format!("{}{}", self.prefix, word.strip_prefix("./").unwrap_or(word))
            })
            .collect();
        Ok(changed
            .lines()
            .filter(|f| (*f == yaml && before != after) || named.contains(*f))
            .map(str::to_string)
            .collect())
    }

    /// The files of a merge of `base` into `source` that no `generated` command rewrites, without touching a tree.
    pub(crate) fn conflicts(
        &self,
        base: &str,
        source: &str,
        config: &LandConfig,
    ) -> Step<Vec<String>> {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.top)
            .args([
                "merge-tree",
                "--write-tree",
                "--name-only",
                "--no-messages",
                source,
                base,
            ])
            .no_window()
            .output()
            .map_err(|e| stop("land.git", e.to_string(), None))?;
        match out.status.code() {
            Some(0) => Ok(Vec::new()),
            Some(1) => {
                let files: Vec<String> = String::from_utf8_lossy(&out.stdout)
                    .lines()
                    .skip(1)
                    .map(str::to_string)
                    .collect();
                not_generated(&files, config, &self.prefix)
            }
            _ => Err(stop(
                "land.git",
                String::from_utf8_lossy(&out.stderr).trim(),
                None,
            )),
        }
    }
}

/// Whether `glob` of `land.generated` (relative to the project) names `file` (relative to the repository).
fn names(glob: &str, prefix: &str, file: &str) -> Step<bool> {
    let Some(file) = file.strip_prefix(prefix) else {
        return Ok(false);
    };
    let rule = [atlas_core::affected::CheckRule {
        matches: vec![glob.to_string()],
        ..Default::default()
    }];
    let reach = atlas_core::affected::reach(&rule, &[], &[file.to_string()])
        .map_err(|e| stop("land.bad_config", e, None))?;
    Ok(!reach.hits[0].is_empty())
}

fn not_generated(files: &[String], config: &LandConfig, prefix: &str) -> Step<Vec<String>> {
    let mut left = Vec::new();
    'files: for file in files {
        for glob in config.generated.keys() {
            if names(glob, prefix, file)? {
                continue 'files;
            }
        }
        left.push(file.clone());
    }
    Ok(left)
}

/// The landing's own worktree of one branch.
pub(crate) struct Landing<'a> {
    repo: &'a Repo,
    pub dir: PathBuf,
}

impl<'a> Landing<'a> {
    /// The worktree at `source`, detached. One a killed run left is taken back to a clean checkout of `source`; only
    /// what git ignores (builds, dependencies) stays. A folder that is not ours is never touched.
    pub(crate) fn prepare(repo: &'a Repo, parent: &Path, branch: &str, source: &str) -> Step<Self> {
        let failed = |e: String| stop("land.worktree", e, None);
        crate::worktrees::local::prepare_parent(parent).map_err(failed)?;
        let dir = parent.join(format!("land-{}", crate::worktrees::naming::slug(branch)));
        let lock = format!("{OWNER} landing {branch}");
        let dir_s = dir.to_string_lossy().into_owned();
        let landing = Self { repo, dir };
        if landing.dir.exists() {
            if !landing.ours() {
                return Err(stop(
                    "land.worktree_taken",
                    format!("{dir_s} exists and is not a landing worktree of this repository"),
                    None,
                ));
            }
            // Fails when no merge was left open.
            let _ = landing.git(&["merge", "--abort"]);
            landing
                .git(&["checkout", "--quiet", "--force", "--detach", source])
                .map_err(failed)?;
            landing.git(&["clean", "--quiet", "-fd"]).map_err(failed)?;
        } else {
            // A folder removed by hand leaves git's locked record behind.
            if repo
                .git(&["worktree", "list", "--porcelain"])
                .is_ok_and(|l| l.contains(&lock))
            {
                let _ = repo.git(&["worktree", "unlock", &dir_s]);
                let _ = repo.git(&["worktree", "prune"]);
            }
            repo.git(&[
                "worktree", "add", "--quiet", "--lock", "--reason", &lock, "--detach", &dir_s,
                source,
            ])
            .map_err(failed)?;
            atlas_core::hygiene::mark_never_index(parent);
        }
        Ok(landing)
    }

    /// Whether git has this folder as a worktree locked by a landing.
    fn ours(&self) -> bool {
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let mine = real(&self.dir);
        self.repo
            .git(&["worktree", "list", "--porcelain"])
            .is_ok_and(|list| {
                list.split("\n\n").any(|block| {
                    let path = block.lines().find_map(|l| l.strip_prefix("worktree "));
                    path.is_some_and(|p| real(Path::new(p)) == mine)
                        && block
                            .lines()
                            .any(|l| l.starts_with(&format!("locked {OWNER}")))
                })
            })
    }

    pub(crate) fn git(&self, args: &[&str]) -> Result<String, String> {
        git::run(&self.dir, args, None).map(|s| s.trim_end().to_string())
    }

    pub(crate) fn head(&self) -> Step<String> {
        self.git(&["rev-parse", "HEAD"])
            .map_err(|e| stop("land.git", e, None))
    }

    /// Merges `base_ref` and writes the generated files again, each in a signed-off commit.
    pub(crate) fn merge(&self, t: &Target, base_ref: &str, config: &LandConfig) -> Step<()> {
        let failed = |e: String| stop("land.merge_failed", e, None);
        let message = format!("Merge {base_ref} into {}", t.branch);
        let merged = self.git(&[
            "merge",
            "--no-ff",
            "--signoff",
            "--no-edit",
            "-m",
            &message,
            base_ref,
        ]);
        if let Err(said) = merged {
            let files: Vec<String> = self
                .git(&["diff", "--name-only", "--diff-filter=U"])
                .map_err(failed)?
                .lines()
                .map(str::to_string)
                .collect();
            if files.is_empty() {
                return Err(failed(said));
            }
            let left = not_generated(&files, config, &self.repo.prefix)?;
            if !left.is_empty() {
                return Err(self.give_up(t, left));
            }
            self.resolve(t, &files, config)?;
            self.git(&["commit", "--quiet", "--signoff", "--no-edit"])
                .map_err(failed)?;
        } else if !config.generated.is_empty() {
            self.regenerate(config, &BTreeSet::new())?;
            if !self
                .git(&["diff", "--cached", "--name-only"])
                .map_err(failed)?
                .is_empty()
            {
                self.git(&[
                    "commit",
                    "--quiet",
                    "--signoff",
                    "-m",
                    "chore: regenerate generated files",
                ])
                .map_err(failed)?;
            }
        }
        // What is checked must be what is pushed.
        let dirty = self.git(&["status", "--porcelain"]).map_err(failed)?;
        if !dirty.is_empty() {
            return Err(stop(
                "land.regenerate_dirty",
                format!(
                    "the generated commands changed files no `land.generated` glob names: {dirty}"
                ),
                None,
            ));
        }
        Ok(())
    }

    fn give_up(&self, t: &Target, files: Vec<String>) -> Box<super::Stop> {
        let _ = self.git(&["merge", "--abort"]);
        conflict_stop(self.repo, &t.branch, &t.base, files)
    }

    /// Each conflicted file goes to the commands whose globs name it, with its markers and its path in
    /// `ATLAS_LAND_FILE`; then the other commands run. What still has a marker is a conflict like any other.
    fn resolve(&self, t: &Target, files: &[String], config: &LandConfig) -> Step<()> {
        let failed = |e: String| stop("land.merge_failed", e, None);
        let mut ran = BTreeSet::new();
        for file in files {
            let path = self.dir.join(file);
            // A side that deleted it, or a binary: there is no marker to work on, the command writes it whole.
            let marked = std::fs::read_to_string(&path)
                .is_ok_and(|text| text.lines().any(|l| l.starts_with("<<<<<<< ")));
            if !marked && self.git(&["checkout", "--theirs", "--", file]).is_err() {
                let _ = std::fs::remove_file(&path);
            }
            for (glob, command) in &config.generated {
                if names(glob, &self.repo.prefix, file)? {
                    self.generate(command, Some(&path))?;
                    ran.insert(command.as_str());
                }
            }
        }
        for file in files {
            self.git(&["add", "--all", "--", file]).map_err(failed)?;
        }
        self.regenerate(config, &ran)?;
        let left: Vec<String> = files.iter().filter(|f| self.marked(f)).cloned().collect();
        if left.is_empty() {
            Ok(())
        } else {
            Err(self.give_up(t, left))
        }
    }

    /// Whether the staged `file` still has a conflict marker. `--check` also reports whitespace, which is nobody's
    /// conflict.
    fn marked(&self, file: &str) -> bool {
        Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(["diff", "--cached", "--check", "--", file])
            .env("LC_ALL", "C")
            .no_window()
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("leftover conflict marker"))
    }

    fn generate(&self, command: &str, file: Option<&Path>) -> Step<()> {
        let (ok, said) = self.shell_with(command, file)?;
        if ok {
            return Ok(());
        }
        Err(stop(
            "land.regenerate_failed",
            format!("`{command}` failed: {said}"),
            None,
        ))
    }

    /// Runs every generated command not in `ran` and stages the files the globs name.
    fn regenerate(&self, config: &LandConfig, ran: &BTreeSet<&str>) -> Step<()> {
        for command in config.generated.values().collect::<BTreeSet<_>>() {
            if !ran.contains(command.as_str()) {
                self.generate(command, None)?;
            }
        }
        for glob in config.generated.keys() {
            let spec = format!(":(glob){}{glob}", self.repo.prefix);
            // Fails for a glob that matches no file.
            let _ = self.git(&["add", "--all", "--", &spec]);
        }
        Ok(())
    }

    /// A command of the project in this worktree: whether it succeeded, and the end of what it said.
    pub(crate) fn shell(&self, command: &str) -> Step<(bool, String)> {
        self.shell_with(command, None)
    }

    fn shell_with(&self, command: &str, file: Option<&Path>) -> Step<(bool, String)> {
        let mut shell = atlas_core::sys::shell(command);
        match file {
            Some(file) => shell.env("ATLAS_LAND_FILE", file),
            None => shell.env_remove("ATLAS_LAND_FILE"),
        };
        let out = shell
            .current_dir(self.dir.join(&self.repo.prefix))
            .envs(self.repo.env.iter().map(|(k, v)| (k, v)))
            .no_window()
            .output()
            .map_err(|e| stop("land.command", format!("cannot run `{command}`: {e}"), None))?;
        let said = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let lines: Vec<&str> = said.trim().lines().collect();
        Ok((
            out.status.success(),
            lines[lines.len().saturating_sub(20)..].join("\n"),
        ))
    }

    /// What a new checkout of the project needs before its checks run: the seed and `worktree.setup` of its config.
    pub(crate) fn set_up(&self) -> Step<()> {
        let root = self.dir.join(&self.repo.prefix);
        let Ok(config) = atlas_config::load(&root) else {
            // A project without a readable config has no setup; `check` reports what is wrong with it.
            return Ok(());
        };
        let seed = config.worktree.as_ref().and_then(|w| w.seed.clone());
        let main = self.repo.top.join(&self.repo.prefix);
        let plan = atlas_core::seed::plan(&main, &root, seed.as_deref());
        if !plan.items.is_empty() {
            atlas_core::seed::run(&main, &root, plan);
        }
        let setup = config
            .setup_command()
            .map_err(|e| stop("land.setup", e, None))?;
        if let Some(command) = setup {
            let (ok, said) = self.shell(&command)?;
            if !ok {
                return Err(stop(
                    "land.setup",
                    format!("worktree.setup failed: {said}"),
                    None,
                ));
            }
        }
        Ok(())
    }

    /// A push without force. `false`: the remote ref is not where this commit can fast-forward it from.
    pub(crate) fn push(&self, refspec: &str) -> Step<bool> {
        match self.git(&["push", "--quiet", "origin", refspec]) {
            Ok(_) => Ok(true),
            Err(e)
                if e.contains("non-fast-forward")
                    || e.contains("fetch first")
                    || e.contains("stale info") =>
            {
                Ok(false)
            }
            Err(e) => Err(stop(
                "land.push_refused",
                format!("git push origin {refspec}: {e}"),
                None,
            )),
        }
    }

    /// Our own folder, once its commit is pushed.
    pub(crate) fn remove(&self) {
        let dir = self.dir.to_string_lossy().into_owned();
        let _ = self.repo.git(&["worktree", "unlock", &dir]);
        // A leftover is reused by the next landing of the branch.
        let _ = self.repo.git(&["worktree", "remove", "--force", &dir]);
    }
}
