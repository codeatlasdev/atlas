//! Crewmate project checkout and atlas.yaml discovery.
//!
//! Git projects use a shared clone + per-crewmate worktree pattern:
//!   `<base>/projects/<slug>/`  — shared bare-ish clone (fetchable)
//!   `<base>/crew/<id>/work/`   — git worktree for this crewmate
//!
//! Path projects are validated and returned as-is.

use atlas_core::worktree_lock::{Lock, norm, reason_for_app, reason_in};
use std::path::{Path, PathBuf};

use crate::crew::gitrun::Git;
use crate::crew::mirror::Mirror;
use crate::crew::spawn::layout::Isolated;
use crate::crew::store::{ProjectRef, crewmate_dir_in};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

// ─── prepare ──────────────────────────────────────────────────────────────────

/// `<base>/crew/<id>/work/`: the crewmate's git worktree (or the folder of a crewmate without a project).
pub fn work_dir(base_dir: &Path, crewmate_id: &str) -> PathBuf {
    crewmate_dir_in(base_dir, crewmate_id).join("work")
}

/// `<base>/crew/<id>/tasks/`, or `/var/lib/atlas-cm/<slug>/tasks` for a crewmate that runs as its own user: where the
/// worktrees of tasks that run beside others live (#802). Provisioning makes the isolated one (root's slug dir cannot
/// be written by the crewmate).
pub fn tasks_dir(base_dir: &Path, crewmate_id: &str, iso: Option<&Isolated>) -> PathBuf {
    match iso {
        Some(iso) => iso.tasks(),
        None => crewmate_dir_in(base_dir, crewmate_id).join("tasks"),
    }
}

/// The worktree made for `task_id` alone, when it has one (a crewmate that runs several tasks at once gives each its own).
fn own_tree(
    base_dir: &Path,
    crewmate_id: &str,
    task_id: Option<&str>,
    iso: Option<&Isolated>,
) -> Option<PathBuf> {
    let task_id = task_id.filter(|t| crate::crew::pane::is_plain_name(t))?;
    // tree-access: stat of an entry of `tasks/`, under the store or the root-owned slug dir; nothing is opened or followed
    let dir = tasks_dir(base_dir, crewmate_id, iso).join(task_id);
    dir.is_dir().then_some(dir)
}

/// The tree a task of crewmate `crewmate_id` runs in: `/var/lib/atlas-cm/<slug>/work` when the crewmate runs as its own
/// user (the agent cannot enter the crew home), else [`work_dir`]. `task_id` is the task, or `None` for code that has no
/// task in hand and wants the crewmate's own tree (its file watcher, its shell, `locate`).
///
/// The one place that decides which tree a task works in. A task that has a worktree of its own (a crewmate that runs
/// several tasks at once, #802: [`add_task_tree`]) works there, for as long as it lives; every other task gets the
/// crewmate's tree (each starts clean at its base, [`start_task`]).
pub fn task_tree(
    base_dir: &Path,
    crewmate_id: &str,
    task_id: Option<&str>,
    iso: Option<&Isolated>,
) -> PathBuf {
    if let Some(own) = own_tree(base_dir, crewmate_id, task_id, iso) {
        return own;
    }
    match iso {
        Some(iso) => iso.work(),
        None => work_dir(base_dir, crewmate_id),
    }
}

/// Where this crewmate's agent works, without preparing anything: the `work/` checkout of a Git
/// project, the folder of a Path project, else its own `workdir` or `work/`. The same answer
/// `runner::prompt::prepare_work_dir` ends up with, for code that only needs to read the tree.
/// A crewmate that runs as its own Linux user works in its own folder (`iso`), like the agent does.
/// `task_id` as in [`task_tree`].
pub fn current_work_dir(
    base_dir: &Path,
    crewmate: &crate::crew::store::Crewmate,
    task_id: Option<&str>,
    iso: Option<&Isolated>,
) -> Result<PathBuf, String> {
    let dir = match &crewmate.project {
        Some(ProjectRef::Git { .. }) => task_tree(base_dir, &crewmate.id, task_id, iso),
        Some(ProjectRef::Path { path }) => prepare_path(path)?,
        None => crewmate
            .workdir
            .as_ref()
            .map(PathBuf::from)
            .unwrap_or_else(|| task_tree(base_dir, &crewmate.id, task_id, iso)),
    };
    // tree-access: `work/` is an entry of the root-owned slug dir (nobody can replace it) or an operator-set path; stat only
    if dir.is_dir() {
        Ok(dir)
    } else {
        Err(format!(
            "no work tree yet at {}: the crewmate has not run a task here",
            dir.display()
        ))
    }
}

/// Ensure the project is checked out and return the working directory for the crewmate.
///
/// For `Git`: shared clone + per-crewmate worktree, or, for a crewmate that runs as its own user, its
/// own full clone in its directory (a worktree's `.git` points into the shared clone, which lives in
/// the crew home the agent cannot read).
/// For `Path`: validate the path is an existing directory and return it.
pub async fn prepare(
    project: &ProjectRef,
    crewmate_id: &str,
    base_dir: &Path,
    iso: Option<Isolated>,
    git: &Git,
) -> Result<PathBuf, String> {
    match project {
        ProjectRef::Git { url, branch } => match iso {
            Some(iso) => prepare_isolated(url, branch.as_deref(), &iso, git).await,
            None => prepare_git(url, branch.as_deref(), crewmate_id, base_dir).await,
        },
        ProjectRef::Path { path } => prepare_path(path),
    }
}

// ─── fetch and start a task ───────────────────────────────────────────────────

/// Fetch the project's latest refs (git only; changes no branch and no file of the tree).
///
/// For a worktree of the shared clone: fetches in the shared repo. For a crewmate that runs as its own user: its
/// checkout is a full clone, so it fetches **in its own `work_dir`** (never in a directory its own git output names: it is
/// the crewmate's to change), after hostd brought `mirror` up to date when the crewmate has no GitHub token of its own.
///
/// `git` runs every command: the crewmate itself for an isolated checkout (its `.git/config` is the
/// crewmate's), hostd otherwise.
pub(crate) async fn fetch(
    work_dir: &Path,
    git: &Git,
    mirror: Option<&Mirror>,
) -> Result<(), String> {
    let upload_pack = mirror.map(Mirror::upload_pack);
    if git.is_crewmate() {
        if let Some(m) = mirror
            && let Err(e) = m.refresh().await
        {
            // i18n-ignore: log
            eprintln!(
                "atlas crew: mirror of {} not refreshed: {e}",
                work_dir.display()
            );
        }
        // A clone made before the mirror (or under the other mode) is moved to the current one: its `origin` reads
        // the mirror and pushes to the project.
        if let Some(m) = mirror {
            let _ = git_out(
                git,
                Some(work_dir),
                &["remote", "set-url", "origin", &m.local_url()],
                false,
            )
            .await;
            let _ = git_out(
                git,
                Some(work_dir),
                &["remote", "set-url", "--push", "origin", m.url()],
                false,
            )
            .await;
        } else {
            leave_the_mirror(work_dir, git).await;
        }
        // The refspec is given here: the clone's configuration has none for `origin`, so that a task's own fetch (which gets one from
        // the helper, into a namespace of its own) never writes the refs hostd fetches (#1004, N3).
        let mut args = fetch_args("fetch", &upload_pack);
        args.extend(["origin", ORIGIN_REFSPEC]);
        if let Err(e) = git_out(git, Some(work_dir), &args, true).await {
            // i18n-ignore: log
            eprintln!("atlas crew: fetch in {} failed: {e}", work_dir.display());
        }
    } else {
        // Find the shared (main) worktree via `git worktree list --porcelain`.
        let list = git_out(
            git,
            Some(work_dir),
            &["worktree", "list", "--porcelain"],
            false,
        )
        .await
        .unwrap_or_default();
        let shared = list
            .lines()
            .find_map(|l| l.strip_prefix("worktree "))
            .map(|s| PathBuf::from(s.trim()));
        if let Some(shared_dir) = shared {
            let _ = git_out(git, Some(&shared_dir), &["fetch", "--quiet"], true).await;
        }
    }
    Ok(())
}

/// The other direction of the move above: a crewmate that now has a GitHub token of its own reads the project again.
/// Its `origin` still names hostd's mirror (which nothing refreshes any more), with the project as push URL; both go
/// back to the project. A checkout whose `origin` is anything else (the operator's own setting) is left alone.
async fn leave_the_mirror(work_dir: &Path, git: &Git) {
    // `remote get-url`, not `config`: the helper runs `remote`, not `config`.
    let get = |args: &'static [&'static str]| async move {
        git_out(git, Some(work_dir), args, false).await.ok()
    };
    let (Some(origin), Some(project)) = (
        get(&["remote", "get-url", "origin"]).await,
        get(&["remote", "get-url", "--push", "origin"]).await,
    ) else {
        return;
    };
    if !super::mirror::is_mirror_of(&origin, &project) {
        return;
    }
    let _ = git_out(
        git,
        Some(work_dir),
        &["remote", "set-url", "origin", &project],
        false,
    )
    .await;
    // Every push URL goes: `origin` is the project now, which is where a push goes.
    let _ = git_out(
        git,
        Some(work_dir),
        &["remote", "set-url", "--delete", "--push", "origin", "."],
        false,
    )
    .await;
}

/// The directory below `refs/remotes` that holds the remote-tracking refs of each task that has a worktree of its own:
/// `refs/remotes/atlas-task/<task>/<branch>`, the only ones its `git fetch` and `git push` may write (`spawn::sandbox::remote_env`).
pub const TASK_REMOTES: &str = "atlas-task";

/// What hostd fetches from `origin` into the clone: the remote's branches, under the names every task starts from.
const ORIGIN_REFSPEC: &str = "+refs/heads/*:refs/remotes/origin/*";

/// `<sub> --quiet [--upload-pack=<cmd>]`: the crewmate's reads of hostd's mirror name the command that may serve it.
fn fetch_args<'a>(sub: &'a str, upload_pack: &'a Option<String>) -> Vec<&'a str> {
    let mut args = vec![sub, "--quiet"];
    // No tags: a tag of the remote's could be named like a branch hostd starts from (round 4, H1).
    if sub == "fetch" {
        args.push("--no-tags");
    }
    if let Some(u) = upload_pack {
        args.push("--upload-pack");
        args.push(u);
    }
    args
}

/// A folder project (`ProjectRef::Path`, the operator's own checkout, if it is one): fetched, and fast-forwarded when it
/// has no local modifications. Never moved to another branch or cleaned: it is not the crew's tree. Failures are ignored.
pub async fn refresh_folder(dir: &Path, git: &Git) {
    let _ = fetch(dir, git, None).await;
    let clean = git_out(git, Some(dir), &["status", "--porcelain"], false)
        .await
        .is_ok_and(|s| s.is_empty());
    if clean {
        let _ = git_out(git, Some(dir), &["pull", "--quiet", "--ff-only"], true).await;
    }
}

/// What one task starts from (see [`start_task`]).
pub struct TaskStart<'a> {
    pub crewmate_id: &'a str,
    pub task_id: &'a str,
    /// The task that ran in this tree before this one: what it left is named after it.
    pub previous: Option<&'a str>,
    /// The project's branch (`project.branch`); `None`: the remote's default.
    pub branch: Option<&'a str>,
    /// The branch of the pull request the task is about (a failed check, a review comment): the base instead of
    /// the project's, when the remote has it. Already a plain ref name (`triggers::github_events::pr_branch`).
    pub pr_branch: Option<&'a str>,
    /// A worktree made for this task alone (see [`add_task_tree`]) gets a local branch of its own, `<this>/<base>`: git
    /// allows a branch in one worktree only, and the crewmate's own tree has the other. A fresh worktree has nothing of a
    /// previous task to keep.
    pub task_branch: Option<&'a str>,
    /// The task runs again after a restart (or after a wait for an answer): it continues its own work, so its tree is
    /// left as it is.
    pub resume: bool,
}

/// Put the tree of a starting task on its base, clean: fetch, keep what the last task left, check the base out.
///
/// The base is the task's PR branch when it has one the remote knows, else the project's branch, else the remote's
/// default. What the last task left (another branch's commits no remote has, edits, new files) is committed on a new
/// branch `crew/<crewmate>/leftover-<task>` (`task` is the one that left it) and its names are returned, for the audit:
/// nothing is ever discarded, and a tree that cannot be kept fails the start instead of being reset.
///
/// The tree's local branch follows the base: `atlas/<crewmate>/<base>` in a worktree of the shared clone (git allows a
/// branch in one worktree only), the base's own name in an isolated crewmate's own clone. `git` is who runs it, as in
/// [`fetch`]. Uncommitted work of a task that is **resumed** is its own: only the fetch runs.
pub async fn start_task(
    work: &Path,
    git: &Git,
    mirror: Option<&Mirror>,
    t: &TaskStart<'_>,
) -> Result<Vec<String>, String> {
    start_task_at(work, work, git, mirror, t).await
}

/// [`start_task`] where the fetches run in `fetch_in`: the crewmate's clone for a task's own worktree, so what is fetched lands in
/// the clone's objects (a task's git writes the objects it makes to a store of its own, `spawn::sandbox::object_env`) and every
/// later task finds it.
async fn start_task_at(
    work: &Path,
    fetch_in: &Path,
    git: &Git,
    mirror: Option<&Mirror>,
    t: &TaskStart<'_>,
) -> Result<Vec<String>, String> {
    fetch(fetch_in, git, mirror).await?;
    if t.resume {
        return Ok(vec![]);
    }
    if t.branch.is_some_and(|b| b.is_empty() || b.starts_with('-')) {
        return Err(format!(
            "project branch {:?} is not a branch name",
            t.branch
        ));
    }
    let g = Tree { git, work };
    let fetcher = Tree {
        git,
        work: fetch_in,
    };

    // The base: the PR's branch (fetched by name when the general fetch did not bring it), the project's, the default.
    let mut base = None;
    if let Some(p) = t.pr_branch {
        let remote_ref = format!("refs/remotes/origin/{p}");
        if !g.has_ref(&remote_ref).await {
            let upload_pack = mirror.map(Mirror::upload_pack);
            let refspec = format!("{p}:{remote_ref}");
            let mut args = fetch_args("fetch", &upload_pack);
            args.extend(["origin", &refspec]);
            let _ = fetcher.out(&args, true).await;
        }
        if g.has_ref(&remote_ref).await {
            base = Some(p.to_string());
        }
    }
    let base = match (base, t.branch) {
        (Some(b), _) => b,
        (None, Some(b)) => b.to_string(),
        (None, None) => remote_default_branch(&fetcher, mirror).await?,
    };
    let local = match t.task_branch {
        Some(own) => format!("{own}/{base}"),
        None if git.is_crewmate() => base.clone(),
        None => format!("atlas/{}/{base}", t.crewmate_id),
    };

    // A worktree made for this task has nothing to keep: straight to its base.
    if t.task_branch.is_some() {
        checkout_base(&g, git, &local, &base).await?;
        return Ok(vec![]);
    }

    // What the last task left: edits and new files, and commits no remote has (on HEAD, or on the branch about to be
    // reset). Each goes on a branch of its own first.
    let prefix = format!("crew/{}/leftover-", t.crewmate_id);
    let wanted = format!("{prefix}{}", ref_part(t.previous.unwrap_or(t.task_id)));
    let mut kept = vec![];
    // i18n-ignore: git commit message, machine output
    let msg = "Atlas crew: what the previous task left in the work tree";
    kept.extend(g.keep_what_is_left(&wanted, msg, None).await?);
    let local_ref = format!("refs/heads/{local}");
    if g.has_ref(&local_ref).await && g.has_unpushed(&local_ref, Some(&prefix), None).await {
        let name = g.free_branch(&wanted).await?;
        g.out(&["checkout", "-q", "-b", &name, &local], false)
            .await?;
        kept.push(name);
    }

    checkout_base(&g, git, &local, &base).await?;
    Ok(kept)
}

/// What [`continue_from`] made of the work an earlier task left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Continued {
    /// The tree is on the earlier work (its files, as that task left them), on the branch it already was on.
    On,
    /// The project's branch already holds that work (it was merged, in whatever way): the tree stays on its base.
    InBase,
    /// The ref that held it is gone.
    Gone,
}

/// The most files of the earlier work compared with the base to tell that it was merged: the request to the spawn helper is bounded.
const MERGED_CHECK_FILES: usize = 100;

/// Start a follow-up from what an earlier task left: `source` is the full ref that holds it (a leftover branch `refs/heads/crew/<id>/leftover-<task>`,
/// or a branch the task pushed, `refs/remotes/origin/<branch>`). Called when the tree is clean on its base (after [`start_task`] or
/// [`start_task_tree`]). The tree keeps its branch (and the tracking [`checkout_base`] set up), moved to the earlier work, so the
/// diff the review and the guards read (since where the branch left the base) is that work and what this task adds.
///
/// The work is left where it was and the tree stays on the base when every file it changed (up to [`MERGED_CHECK_FILES`]) is the
/// base's file already: a branch that was merged (squashed ones too: the content, not the commits, says so) has nothing to continue.
pub async fn continue_from(work: &Path, git: &Git, source: &str) -> Result<Continued, String> {
    let g = Tree { git, work };
    if !g.has_ref(source).await {
        return Ok(Continued::Gone);
    }
    let local = g
        .out(&["symbolic-ref", "--short", "-q", "HEAD"], false)
        .await?;
    // Where the earlier work left the base: what it changed is measured from there (a branch of unrelated history is all its own).
    let fork = g.out(&["merge-base", "HEAD", source], false).await.ok();
    let changed = match &fork {
        Some(fork) => {
            g.out(
                &[
                    "diff",
                    "--name-only",
                    "-z",
                    "--no-renames",
                    fork.as_str(),
                    source,
                    "--",
                ],
                false,
            )
            .await?
        }
        None => String::new(),
    };
    let files: Vec<&str> = changed.split('\0').filter(|f| !f.is_empty()).collect();
    if fork.is_some() {
        if files.is_empty() {
            return Ok(Continued::InBase);
        }
        let mut args = vec![
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "HEAD",
            source,
            "--",
        ];
        args.extend(files.iter().take(MERGED_CHECK_FILES).copied());
        if g.out(&args, false).await?.is_empty() {
            return Ok(Continued::InBase);
        }
    }
    g.out(
        &["checkout", "-q", "-B", &local, "--no-track", source],
        false,
    )
    .await?;
    Ok(Continued::On)
}

/// Put the tree on branch `local`, reset to hostd's `origin/<base>` (the ref hostd fetched, which no task can write), tracking it.
/// For a crewmate that runs as its own user, git cannot set the tracking up itself (it looks for a fetch refspec of the remote in
/// the clone's configuration, which has none: a task fetches into a namespace of its own, #1004 N3), so the two keys are written.
async fn checkout_base(g: &Tree<'_>, git: &Git, local: &str, base: &str) -> Result<(), String> {
    // The full name: `origin/<base>` also names `refs/tags/origin/<base>` and `refs/heads/origin/<base>`, which git prefers (a tag
    // pushed to the remote, or a ref an unconfined task wrote, would choose what every task starts from; #1004, round 4 H1).
    let start = format!("refs/remotes/origin/{base}");
    if !git.is_crewmate() {
        return g
            .out(&["checkout", "-q", "-B", local, "--track", &start], true)
            .await
            .map(|_| ());
    }
    g.out(&["checkout", "-q", "-B", local, "--no-track", &start], true)
        .await?;
    let merge = format!("refs/heads/{base}");
    for (suffix, value) in [("remote", "origin"), ("merge", merge.as_str())] {
        g.out(
            &[
                "config",
                "--local",
                &format!("branch.{local}.{suffix}"),
                value,
            ],
            false,
        )
        .await?;
    }
    Ok(())
}

/// The branch the remote says is its default: asked of the remote, never read from `refs/remotes/origin/HEAD` (a ref a task could
/// have pointed at a branch of its own choosing, #1004 N3).
async fn remote_default_branch(
    fetcher: &Tree<'_>,
    mirror: Option<&Mirror>,
) -> Result<String, String> {
    let upload_pack = mirror.map(Mirror::upload_pack);
    let mut args = vec!["ls-remote", "--symref"];
    if let Some(u) = &upload_pack {
        args.extend(["--upload-pack", u]);
    }
    args.extend(["origin", "HEAD"]);
    let out = fetcher.out(&args, true).await.map_err(|e| {
        format!("the remote was not asked for its default branch ({e}); set the project's branch")
    })?;
    out.lines()
        .find_map(|l| l.strip_prefix("ref: refs/heads/")?.split('\t').next())
        .filter(|b| !b.is_empty() && !b.starts_with('-'))
        .map(str::to_string)
        .ok_or_else(|| {
            "the remote's HEAD is not a branch (detached): set the project's branch".to_string()
        })
}

/// The local branch of the worktree made for `task_id` of `crewmate_id` (its base follows, see [`TaskStart::task_branch`]).
pub fn task_branch(crewmate_id: &str, task_id: &str) -> String {
    format!("atlas/{crewmate_id}/task-{}", ref_part(task_id))
}

/// Make the worktree of one task of a crewmate that runs several at once and put it on the task's base: `<tasks dir>/<task>`,
/// a linked worktree of the crewmate's own tree `main` (so of its clone, or of the shared clone), with nothing checked out
/// until [`start_task`] (with [`TaskStart::task_branch`]) does. One at a time per repository: two checkouts that set up a
/// tracking branch at once both write the repository's config and one fails on its lock. `git` runs it (the crewmate itself
/// for an isolated one). A tree that is already there (a restart) is only fetched.
pub async fn start_task_tree(
    main: &Path,
    tree: &Path,
    git: &Git,
    mirror: Option<&Mirror>,
    t: &TaskStart<'_>,
) -> Result<Vec<String>, String> {
    let lock = checkout_lock(main);
    let _one_at_a_time = lock.lock().await;
    // The tasks of this clone are confined from here on: what an unconfined one left in its config is not theirs to run.
    if git.is_crewmate() {
        seal_clone(main, git).await?;
    }
    // tree-access: stat of the task's own entry under `tasks/`
    if !tree.join(".git").exists() {
        let tree_str = tree.to_string_lossy().into_owned();
        release_lock(git, main, &tree_str).await;
        // An entry left by a crash names this task: `worktree add` would call the new one `<task>1`, and git for the task
        // (the helper pins it to `worktrees/<task>`, the write sandbox grants it) would not find it.
        let _ = git_out(git, Some(main), &["worktree", "prune"], false).await;
        git_out(
            git,
            Some(main),
            &[
                "worktree",
                "add",
                "--no-checkout",
                "--detach",
                "--lock",
                "--reason",
                &reason_for_app(t.task_id),
                &tree_str,
            ],
            false,
        )
        .await?;
    }
    start_task_at(tree, main, git, mirror, t).await
}

/// Whether the clone's config key `key` (`section.name` or `section.subsection.name`, as `config --list --name-only` prints it)
/// is one hostd or git sets: the repository's format and extensions (not `worktreeConfig`), where `origin` is, branch tracking, the
/// author. No other remote is kept. A remote's fetch refspec
/// is not kept: hostd names it on each fetch, and a task's own fetch gets one that lands in its own namespace (#1004, N3). Anything else
/// (a program git runs: `core.fsmonitor`, `core.sshCommand`, filters, `credential.helper`, `alias.*`, `include.path`,
/// `remote.<n>.uploadpack`, `url.<base>.insteadOf`, `http.*`) is not.
fn clone_config_kept(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    let (Some((section, rest)), Some((_, name))) = (key.split_once('.'), key.rsplit_once('.'))
    else {
        return false;
    };
    // A subsection's own name keeps its case in git, but only the shape matters here: `section.sub.name`.
    let has_sub = rest.contains('.');
    // `remote.<sub>.url`: only `origin`, the one remote hostd made.
    let origin = rest.strip_suffix(&format!(".{name}")) == Some("origin");
    matches!(
        (section, has_sub, name),
        (
            "core",
            false,
            "repositoryformatversion"
                | "filemode"
                | "bare"
                | "logallrefupdates"
                | "ignorecase"
                | "precomposeunicode"
                | "symlinks"
                | "autocrlf"
                | "eol"
                | "safecrlf",
        ) | ("branch", true, "remote" | "merge" | "rebase" | "description")
            | ("user", false, "name" | "email")
    ) || (section == "remote" && has_sub && origin && matches!(name, "url" | "pushurl"))
        // The repository's own extensions (its object format, a partial clone's promisor) are kept; `extensions.worktreeConfig` is
        // not: with it every task's `config.worktree` would be read by the git hostd runs unconfined (#1004, N5).
        || (section == "extensions" && !has_sub && name != "worktreeconfig")
}

/// The clone's `.git/config` after unconfined tasks may have written it (#1004): every key that is not [`clone_config_kept`]
/// is removed, and `core.hooksPath` and `core.fsmonitor` are pinned off, so no hook or program of that file runs in any
/// task's git. Run (by the crewmate, through the helper) before a worktree is made for a task. A helper older than the
/// `config` request has no write sandbox either, and the call is skipped.
pub async fn seal_clone(main: &Path, git: &Git) -> Result<(), String> {
    let list = match git_out(
        git,
        Some(main),
        &["config", "--local", "--list", "--name-only"],
        false,
    )
    .await
    {
        Ok(l) => l,
        Err(e) if e.contains("subcommand not allowed") => return Ok(()),
        Err(e) => return Err(format!("the clone's config could not be read: {e}")),
    };
    let mut seen = std::collections::BTreeSet::new();
    for key in list.lines().filter(|k| !k.is_empty() && seen.insert(*k)) {
        if !clone_config_kept(key) {
            git_out(
                git,
                Some(main),
                &["config", "--local", "--unset-all", key],
                false,
            )
            .await
            .map_err(|e| format!("the clone's config key {key} was not removed: {e}"))?;
        }
    }
    for pinned in [
        ["config", "--local", "core.hooksPath", "/dev/null"],
        ["config", "--local", "core.fsmonitor", "false"],
    ] {
        git_out(git, Some(main), &pinned, false)
            .await
            .map_err(|e| format!("the clone's config was not pinned: {e}"))?;
    }
    Ok(())
}

/// What `origin` of the clone is, as hostd knows it, before a task gets a worktree of its own: a URL an unconfined task wrote there
/// (a repository of its own, whose `upload-pack` every confined task's fetch would run) is put back. `url` is the project's. With a
/// `mirror` hostd's own sets both URLs on each fetch ([`fetch`]) and nothing more is needed; otherwise the fetch URL is kept when it
/// is one of the forms of the project's (it is rewritten to `https` when the crewmate has a GitHub App token, `use_project_origin`),
/// else the project's `https` form, and a push URL that is not one of them is removed.
pub async fn pin_origin(
    main: &Path,
    git: &Git,
    mirror: Option<&Mirror>,
    url: &str,
) -> Result<(), String> {
    if mirror.is_some() {
        return Ok(());
    }
    let https = ssh_to_https(url);
    let mut known = vec![url.to_string(), https.clone()];
    if let Some(repo) = parse_github_repo(&https) {
        known.push(format!("https://github.com/{repo}.git"));
    }
    let current = git_out(git, Some(main), &["remote", "get-url", "origin"], false)
        .await
        .unwrap_or_default();
    if !known.iter().any(|k| *k == current.trim()) {
        git_out(
            git,
            Some(main),
            &["remote", "set-url", "origin", &https],
            false,
        )
        .await
        .map_err(|e| format!("origin was not put back to the project's: {e}"))?;
    }
    // `get-url --push` says the fetch URL when there is no push URL of its own.
    let push = git_out(
        git,
        Some(main),
        &["remote", "get-url", "--push", "origin"],
        false,
    )
    .await
    .unwrap_or_default();
    if !known.iter().any(|k| *k == push.trim()) {
        git_out(
            git,
            Some(main),
            &["config", "--local", "--unset-all", "remote.origin.pushurl"],
            false,
        )
        .await
        .map_err(|e| format!("a push URL of origin was not removed: {e}"))?;
    }
    Ok(())
}

/// End of a task that had a worktree of its own: what is left in it (edits, new files, commits no remote has) goes on a
/// branch `crew/<crewmate>/leftover-<task>` first, nothing is discarded, then the worktree and the task's local branch
/// are removed. Returns the leftover branch, if there was anything to keep, and the task branches that could not be
/// deleted (a stale lock, a name the spawn helper refuses): each is logged here and listed for the caller to audit,
/// and the release is a success either way. A tree that cannot be kept is left where it is, with the reason (the task
/// is over either way).
pub async fn remove_task_tree(
    main: &Path,
    tree: &Path,
    crewmate_id: &str,
    task_id: &str,
    git: &Git,
) -> Result<Released, String> {
    let lock = checkout_lock(main);
    let _one_at_a_time = lock.lock().await;
    let g = Tree { git, work: tree };
    let wanted = format!("crew/{crewmate_id}/leftover-{}", ref_part(task_id));
    // What the task left is built inside its own sandbox and put on its branch from the clone, which no task can write: nothing
    // hostd runs here writes in the task's git directory, which the task can fill with links (#1004, N2). What the task committed
    // is in its own object store, which goes with the worktree: the clone fetches it first, from the store, and git hashes
    // everything it receives (an object the task rewrote cannot come in under another's name).
    // i18n-ignore: git commit message, machine output
    let kept = g
        .keep_what_is_left(
            &wanted,
            "Atlas crew: what the task left in its work tree",
            Some(Via { main, task_id }),
        )
        .await?;
    let tree_str = tree.to_string_lossy().into_owned();
    release_lock(git, main, &tree_str).await;
    if let Err(e) = git_out(
        git,
        Some(main),
        &["worktree", "remove", "--force", &tree_str],
        false,
    )
    .await
    {
        let reason = reason_for_app(task_id);
        let lock = ["worktree", "lock", "--reason", &reason, &tree_str];
        let _ = git_out(git, Some(main), &lock, false).await;
        return Err(e);
    }
    let _ = git_out(git, Some(main), &["worktree", "prune"], false).await;
    // Its remote-tracking namespace goes with it (nothing else reads it).
    let ns = format!("refs/remotes/{TASK_REMOTES}/{task_id}/");
    if let Ok(refs) = git_out(
        git,
        Some(main),
        &["for-each-ref", "--format=%(refname)", &ns],
        false,
    )
    .await
    {
        for r in refs.lines().filter(|r| !r.is_empty()) {
            let _ = git_out(
                git,
                Some(main),
                &["update-ref", "--no-deref", "-d", r],
                false,
            )
            .await;
        }
    }
    // The task's own branch only held what the leftover branch (or the remote) has by now.
    let mut undeleted = vec![];
    let pattern = format!("refs/heads/{}/", task_branch(crewmate_id, task_id));
    if let Ok(branches) = git_out(
        git,
        Some(main),
        &["for-each-ref", "--format=%(refname:short)", &pattern],
        false,
    )
    .await
    {
        for b in branches.lines().filter(|b| !b.is_empty()) {
            if let Err(error) = git_out(git, Some(main), &["branch", "-D", b], false).await {
                // i18n-ignore: log
                eprintln!(
                    "atlas crew: crewmate {crewmate_id}: the branch {b} of task {task_id} was not deleted ({error})"
                );
                undeleted.push((b.to_string(), error));
            }
        }
    }
    Ok(Released { kept, undeleted })
}

/// Fetch the commit `tip` (what the task left, built in its sandbox) from the task's object store into the clone `main`.
/// `upload-pack` is given without the store's `core.alternateRefsCommand` (the task writes that file, and git would run the
/// command as the crewmate).
async fn import_task_objects(
    main: &Path,
    tip: &str,
    git: &Git,
    task_id: &str,
) -> Result<(), String> {
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (main, tip, git, task_id);
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let store = main
            .join(".git/worktrees")
            .join(task_id) // tree-access: a path below the crewmate's clone, made by the helper
            .join("atlas-repo.git");
        // tree-access: existence of the task's own store (made by the helper); nothing is read
        if !store.is_dir() {
            return Ok(());
        }
        let store = store.to_string_lossy().into_owned();
        git_out(
            git,
            Some(main),
            &[
                "fetch",
                "--quiet",
                "--no-tags",
                "--no-write-fetch-head",
                "--upload-pack",
                "git -c core.alternateRefsCommand= upload-pack",
                &store,
                tip,
            ],
            false,
        )
        .await
        .map(|_| ())
        .map_err(|e| format!("the task's commits could not be copied into the clone: {e}"))
    }
}

/// What [`remove_task_tree`] leaves to say.
#[derive(Debug, Default)]
pub struct Released {
    /// The leftover branch that holds what the task left, if there was anything.
    pub kept: Option<String>,
    /// The task's own branches that could not be deleted, with git's (or the helper's) reason.
    pub undeleted: Vec<(String, String)>,
}

/// Where what a task's worktree held goes: the crewmate's clone `main`, and the task whose object store has the commit.
struct Via<'a> {
    main: &'a Path,
    task_id: &'a str,
}

/// One tree and who runs git in it.
struct Tree<'a> {
    git: &'a Git,
    work: &'a Path,
}

impl Tree<'_> {
    async fn out(&self, args: &[&str], net: bool) -> Result<String, String> {
        git_out(self.git, Some(self.work), args, net).await
    }

    async fn has_ref(&self, name: &str) -> bool {
        self.out(&["rev-parse", "--verify", "--quiet", name], false)
            .await
            .is_ok()
    }

    /// `tip` has a commit no remote-tracking branch has (and, with `kept_prefix`, no leftover branch of it either). The
    /// remote-tracking branches are `origin`'s (what hostd fetched) and, with `task`, the task's own namespace (what its `git push` updated): a ref
    /// of another remote's name or of another task's namespace says nothing about this task's commits.
    async fn has_unpushed(&self, tip: &str, kept_prefix: Option<&str>, task: Option<&str>) -> bool {
        let kept = kept_prefix.map(|p| format!("--glob=refs/heads/{p}*"));
        let own = task.map(|t| format!("--glob=refs/remotes/{TASK_REMOTES}/{t}/*"));
        // Only `origin` (what hostd fetched) says a commit is pushed: a ref of a task's namespace, which a task writes, never does
        // (a symbolic ref of it to a branch of the clone would make that branch's commits look pushed).
        let mut args = vec!["rev-list", "-n", "1", tip, "--not", "--remotes=origin"];
        args.extend(own.as_deref());
        args.extend(kept.as_deref());
        self.out(&args, false)
            .await
            .is_ok_and(|out| !out.is_empty())
    }

    /// What the tree holds that no remote has: edits and new files, and commits. Each goes on a new branch `wanted` (or
    /// `wanted-2`, ...) first, the files in one commit by `message`; the branch's name is returned. Nothing to keep (a
    /// tree whose `status` lists entries that `add -A` resolves to no change, as a freshly cloned one can) makes no
    /// branch and no commit: a commit with nothing staged fails and would fail the task that is starting.
    ///
    /// `via` is a task's own worktree (a tree its task wrote the git directory of): the commit is built with `write-tree` and
    /// `commit-tree`, which run in the task's sandbox, copied into the clone, and the branch is made there by `update-ref`;
    /// `checkout` and `commit` would write the task's git directory unconfined. Without it (the crewmate's own tree, the one
    /// that is the clone) the tree switches to the new branch and commits on it.
    async fn keep_what_is_left(
        &self,
        wanted: &str,
        message: &str,
        via: Option<Via<'_>>,
    ) -> Result<Option<String>, String> {
        let dirty = !self
            .out(&["status", "--porcelain"], false)
            .await?
            .is_empty();
        if dirty {
            self.out(&["add", "-A"], false).await?;
        }
        let staged = dirty
            && !self
                .out(&["diff", "--cached", "--name-only"], false)
                .await?
                .is_empty();
        // Every tracked file gone from the index while HEAD has files: a tree whose checkout never finished (or was
        // emptied), and a commit of that is the project's deletion. Never kept as a leftover; the task fails instead.
        if staged
            && self.out(&["ls-files"], false).await?.is_empty()
            && self
                .out(&["rev-parse", "--verify", "--quiet", "HEAD^{tree}"], false)
                .await
                .is_ok_and(|tree| tree != EMPTY_TREE)
        {
            return Err(format!(
                "the work tree {} holds none of the project's files (every tracked file is deleted): not committed as a \
                 leftover; restore the files or delete the crewmate's checkout",
                self.work.display()
            ));
        }
        if !staged
            && !self
                .has_unpushed("HEAD", None, via.as_ref().map(|v| v.task_id))
                .await
        {
            return Ok(None);
        }
        let Some(via) = via else {
            let name = self.free_branch(wanted).await?;
            self.out(&["checkout", "-q", "-b", &name], false).await?;
            if staged {
                self.out(
                    &[
                        "commit",
                        "-q",
                        "--no-verify",
                        "--no-gpg-sign",
                        "-m",
                        message,
                    ],
                    false,
                )
                .await?;
            }
            return Ok(Some(name));
        };
        let main = Tree {
            git: self.git,
            work: via.main,
        };
        let name = main.free_branch(wanted).await?;
        let tip = if staged {
            let tree = self.out(&["write-tree"], false).await?;
            let mut args = vec!["commit-tree", tree.as_str()];
            let parent = self
                .out(&["rev-parse", "--verify", "--quiet", "HEAD"], false)
                .await
                .ok();
            if let Some(p) = &parent {
                args.extend(["-p", p.as_str()]);
            }
            args.extend(["-m", message]);
            self.out(&args, false).await?
        } else {
            self.out(&["rev-parse", "--verify", "HEAD"], false).await?
        };
        import_task_objects(via.main, &tip, self.git, via.task_id).await?;
        main.out(&["update-ref", &format!("refs/heads/{name}"), &tip], false)
            .await?;
        Ok(Some(name))
    }

    /// `wanted`, or `wanted-2`, `wanted-3`, ... : the first local branch name that is free.
    async fn free_branch(&self, wanted: &str) -> Result<String, String> {
        for n in 1..100 {
            let name = if n == 1 {
                wanted.to_string()
            } else {
                format!("{wanted}-{n}")
            };
            if !self.has_ref(&format!("refs/heads/{name}")).await {
                return Ok(name);
            }
        }
        Err(format!("no free branch name for {wanted}"))
    }
}

/// `name` as one part of a branch name: letters, digits, `-`, `_` and `.`; anything else becomes `-`.
fn ref_part(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// Take a deleted crewmate's checkout out of the shared clone: `git worktree remove --force` (the
/// agent's uncommitted work goes with the crewmate), a prune of what is left, and its local branches
/// `atlas/<id>/*`. Without it the shared clone keeps the worktree's metadata and the branch forever,
/// and a later `worktree add` for the same branch can refuse. A crewmate with no Git checkout has
/// nothing to remove. Errors are returned so the caller can say what was left; every step still runs.
pub async fn remove_checkout(base_dir: &Path, crewmate_id: &str) -> Result<(), String> {
    let worktree = work_dir(base_dir, crewmate_id);
    // tree-access: the store's own `crew/<id>/work`, a shared-clone worktree of a crewmate that is not isolated
    if !worktree.join(".git").exists() {
        return Ok(());
    }
    // The shared clone is the first entry of the worktree list, read from inside the worktree.
    let list = git_run(&["worktree", "list", "--porcelain"], Some(&worktree)).await?;
    let shared = list
        .lines()
        .find_map(|l| l.strip_prefix("worktree "))
        .map(|s| PathBuf::from(s.trim()))
        .ok_or("git worktree list named no shared clone")?;

    let mut left = vec![];
    let wt = worktree.to_string_lossy().into_owned();
    // Atlas's locks on the crewmate's worktree and on those of tasks that never ended: they all go with its directory,
    // and a locked record would outlive it (`git worktree prune` skips it).
    let own = norm(&worktree.parent().unwrap_or(base_dir).to_string_lossy()) + "/";
    let git = Git::local();
    for tree in list.lines().filter_map(|l| l.strip_prefix("worktree ")) {
        if norm(tree).starts_with(&own) {
            release_lock(&git, &shared, tree).await;
        }
    }
    if let Err(e) = git_run(&["worktree", "remove", "--force", &wt], Some(&shared)).await {
        left.push(e);
    }
    if let Err(e) = git_run(&["worktree", "prune"], Some(&shared)).await {
        left.push(e);
    }
    let pattern = format!("refs/heads/atlas/{crewmate_id}/");
    match git_run(
        &["for-each-ref", "--format=%(refname:short)", &pattern],
        Some(&shared),
    )
    .await
    {
        Ok(branches) => {
            for b in branches.lines().filter(|b| !b.is_empty()) {
                if let Err(e) = git_run(&["branch", "-D", b], Some(&shared)).await {
                    left.push(e);
                }
            }
        }
        Err(e) => left.push(e),
    }
    if left.is_empty() {
        Ok(())
    } else {
        Err(left.join("; "))
    }
}

// ─── atlas.yaml ───────────────────────────────────────────────────────────────

/// Infer `owner/repo` from the `origin` git remote in `work_dir`.
///
/// Handles both HTTPS (`https://github.com/owner/repo`) and SSH
/// (`git@github.com:owner/repo`) remotes.
#[allow(dead_code)]
pub async fn infer_github_repo(work_dir: &Path, git: &Git) -> Option<String> {
    let out = git
        .run(Some(work_dir), &["remote", "get-url", "origin"])
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let remote = String::from_utf8_lossy(&out.stdout).trim().to_string();
    parse_github_repo(&remote)
}

// ─── Internals ────────────────────────────────────────────────────────────────

pub(crate) fn git_slug(url: &str) -> String {
    let encoded = URL_SAFE_NO_PAD.encode(url.as_bytes());
    if encoded.len() > 64 {
        encoded[..64].to_string()
    } else {
        encoded
    }
}

/// Convert a `git@github.com:owner/repo(.git)?` SSH URL to its HTTPS equivalent
/// so that a stored HTTPS credential can authenticate it.
/// Other URLs are returned unchanged.
pub fn ssh_to_https(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("git@github.com:") {
        return format!("https://github.com/{rest}");
    }
    url.to_string()
}

/// Test-only: the program `git_run` starts in place of `git` (a fake that hangs, or records its calls).
#[cfg(test)]
pub(crate) static TEST_GIT_PROGRAM: parking_lot::Mutex<Option<String>> =
    parking_lot::Mutex::new(None);

pub(crate) fn git_program() -> String {
    #[cfg(test)]
    if let Some(p) = TEST_GIT_PROGRAM.lock().clone() {
        return p;
    }
    "git".to_string()
}

/// git in hostd's own tree (the shared clone of a non-isolated crewmate).
async fn git_run(args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    git_out(&Git::local(), cwd, args, true).await
}

/// `args` run by `git` (bounded by a deadline, its process tree killed with it: a clone that never
/// returns used to hold the checkout and the task until the 2 h task timeout, and a cancel could not
/// reach it, #296), its trimmed stdout, or its stderr as the error. `net`: it talks to the network.
pub(super) async fn git_out(
    git: &Git,
    cwd: Option<&Path>,
    args: &[&str],
    net: bool,
) -> Result<String, String> {
    let out = if net {
        git.run_net(cwd, args).await?
    } else {
        git.run(cwd, args).await?
    };
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(super::gitrun::failure(&out))
    }
}

/// Release Atlas's own lock on the worktree `tree` of the repository `main`, so it can be removed or, when its directory
/// is gone, pruned. Another owner's lock stays.
async fn release_lock(git: &Git, main: &Path, tree: &str) {
    let list = ["worktree", "list", "--porcelain"];
    let list = git_out(git, Some(main), &list, false)
        .await
        .unwrap_or_default();
    if matches!(Lock::of(reason_in(&list, tree).as_deref()), Lock::App(_)) {
        let _ = git_out(git, Some(main), &["worktree", "unlock", tree], false).await;
    }
}

/// The lock of one repo's shared clone: two crewmates of the same repo take turns, crewmates of different repos check
/// out at the same time.
fn checkout_lock(shared_dir: &Path) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    type Locks = std::collections::HashMap<PathBuf, std::sync::Arc<tokio::sync::Mutex<()>>>;
    static LOCKS: parking_lot::Mutex<Option<Locks>> = parking_lot::Mutex::new(None);
    LOCKS
        .lock()
        .get_or_insert_with(Default::default)
        .entry(shared_dir.to_path_buf())
        .or_default()
        .clone()
}

/// The branch checked out in `dir`; `None` for a detached HEAD or a folder that is not a git repo.
/// `git` is who runs it (`CrewStore::git_in`: the crewmate itself for its own checkout).
pub async fn current_branch(dir: &Path, git: &Git) -> Option<String> {
    let b = git_out(
        git,
        Some(dir),
        &["symbolic-ref", "--short", "-q", "HEAD"],
        false,
    )
    .await
    .ok()?;
    (!b.is_empty()).then_some(b)
}

async fn prepare_git(
    url: &str,
    branch: Option<&str>,
    crewmate_id: &str,
    base_dir: &Path,
) -> Result<PathBuf, String> {
    let url = ssh_to_https(url);
    let url = url.as_str();
    let slug = git_slug(url);
    let shared_dir = base_dir.join("projects").join(&slug);
    // One checkout of a repo at a time: the clone starts in the background when a crewmate gets its project, and a task
    // may ask for the same checkout while it runs; the second caller waits and then finds it ready (it used to hit a
    // half-made clone). Per repo: a clone of one repo never holds up the checkout of another (#296).
    let lock = checkout_lock(&shared_dir);
    let _one_at_a_time = lock.lock().await;
    let worktree = work_dir(base_dir, crewmate_id);

    // Clone into shared dir if it doesn't exist yet.
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    if !shared_dir.exists() {
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        std::fs::create_dir_all(shared_dir.parent().unwrap_or(base_dir))
            .map_err(|e| format!("mkdir error: {e}"))?;
        let shared_str = shared_dir.to_string_lossy().into_owned();
        // Without old file contents (fetched on demand if the agent digs into history): a full clone of an 8.8 MB repo
        // took 37 s on atlas-test-ship, this one 14 s.
        let mut args: Vec<&str> = vec!["clone", "--filter=blob:none"];
        let branch_owned;
        if let Some(b) = branch {
            args.push("--branch");
            branch_owned = b.to_string();
            args.push(&branch_owned);
        }
        args.push(url);
        args.push(&shared_str);
        git_run(&args, None).await?;
    }

    // Add the per-crewmate worktree if the directory doesn't exist.
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    if !worktree.exists() {
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        std::fs::create_dir_all(worktree.parent().unwrap_or(base_dir))
            .map_err(|e| format!("mkdir error: {e}"))?;
        let wt_str = worktree.to_string_lossy().into_owned();
        // The remote branch to follow: the one asked for, else the remote's default.
        let upstream = match branch {
            Some(b) => format!("origin/{b}"),
            None => {
                git_run(
                    &["rev-parse", "--abbrev-ref", "origin/HEAD"],
                    Some(&shared_dir),
                )
                .await?
            }
        };
        // Each crewmate gets its own local branch tracking it: git refuses a second worktree on a branch already checked
        // out (by the shared clone or another crewmate), and tracking lets `fetch` fast-forward it.
        // The full crewmate id: a prefix of it is not unique, and two crewmates sharing one collided on the same local branch.
        let local = format!(
            "atlas/{crewmate_id}/{}",
            upstream.trim_start_matches("origin/")
        );
        // A directory lost with its record still there (a crash, a removal by hand) is made again.
        release_lock(&Git::local(), &shared_dir, &wt_str).await;
        git_run(&["worktree", "prune"], Some(&shared_dir)).await?;
        git_run(
            &[
                "worktree",
                "add",
                "--lock",
                "--reason",
                &reason_for_app(crewmate_id),
                "--track",
                "-B",
                &local,
                &wt_str,
                &upstream,
            ],
            Some(&shared_dir),
        )
        .await?;
    }

    Ok(worktree)
}

/// The checkout of a crewmate that runs as its own user: a full clone in `<slug>/work`, which is
/// empty after provisioning. The clone is made **by the crewmate** (`git` is the spawn helper's git
/// request, run as its user), so the checkout is its own: it can write `.git` and edit every file, and
/// nothing in it was ever run by hostd. `core.sharedRepository=group` keeps what git writes there
/// writable by the crew group, which is how hostd adds attachments.
/// Idempotent: an existing checkout is returned as it is.
async fn prepare_isolated(
    url: &str,
    branch: Option<&str>,
    iso: &Isolated,
    git: &Git,
) -> Result<PathBuf, String> {
    // Same reason as `prepare_git`: a clone may be asked for twice at once (warm-up and first task).
    static CHECKOUT: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one_at_a_time = CHECKOUT.lock().await;

    let work = iso.work();
    if super::spawn::layout::has_checkout(&work) {
        if !unfinished_checkout(&work, git).await {
            return Ok(work);
        }
        // A clone whose checkout never finished (no index, empty work tree: git lists every file as deleted) is no
        // tree to start a task in; nothing was ever done in it, so it is cloned again.
        discard_clone(&work)?;
    }
    // `work/` comes from provisioning (the crewmate's directory is root's: hostd cannot make it).
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    if !work.is_dir() {
        return Err(format!(
            "{} does not exist: the Linux user {} is not provisioned yet",
            work.display(),
            iso.user
        ));
    }
    let url = ssh_to_https(url);
    let work_str = work.to_string_lossy().into_owned();
    // A crewmate with a GitHub token of its own clones the real URL with it. Any other clones hostd's mirror, which
    // hostd fills with the crew user's login: that token is never given to a process that runs as the crewmate.
    let mirror = (!git.has_own_token()).then(|| Mirror::of(&url, iso));
    let source = match &mirror {
        Some(m) => {
            m.refresh().await?;
            m.local_url()
        }
        None => url.clone(),
    };
    let upload_pack = mirror.as_ref().map(Mirror::upload_pack);
    let mut args: Vec<&str> = vec![
        "clone",
        "--filter=blob:none",
        "-c",
        // What git writes in the checkout stays group-writable: hostd (the crew group) adds attachments.
        "core.sharedRepository=group",
    ];
    // `--upload-pack` serves the clone itself; the checkout of a partial clone and every later blob are fetches git
    // makes on its own from the promisor remote, which read only the checkout's config: without
    // `remote.origin.uploadpack` git < 2.45 refuses the mirror as "dubious ownership" and the checkout fails.
    let uploadpack_cfg = upload_pack
        .as_ref()
        .map(|u| format!("remote.origin.uploadpack={u}"));
    if let (Some(u), Some(cfg)) = (&upload_pack, &uploadpack_cfg) {
        args.push("--upload-pack");
        args.push(u);
        args.push("-c");
        args.push(cfg);
    }
    if let Some(b) = branch {
        args.push("--branch");
        args.push(b);
    }
    args.push(&source);
    args.push(&work_str);
    // Not `git_out`: a clone whose checkout failed leaves the repository without its files (it exits 0 or 128 by the git
    // version), and its stderr is where git says why.
    let cloned = git.run_net(Some(&iso.dir()), &args).await?;
    let said = String::from_utf8_lossy(&cloned.stderr);
    if unfinished_checkout(&work, git).await {
        discard_clone(&work)?;
        return Err(unfinished_checkout_error(&url, &said));
    }
    if !cloned.status.success() {
        return Err(format!("git error: {}", said.trim()));
    }
    if mirror.is_some() {
        // Fetches read the mirror; a push still goes where the project lives.
        git_out(
            git,
            Some(&work),
            &["remote", "set-url", "--push", "origin", &url],
            false,
        )
        .await?;
    }
    Ok(work)
}

/// The tree of the empty tree: what `HEAD^{tree}` is for a commit that holds no file.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// A clone whose checkout did not finish: git made the repository but not the index or the files (`Clone succeeded, but
/// checkout failed`, which exits 0: the blobs of a partial clone could not be fetched), so HEAD's tree is not empty and
/// there is no index: `git status` lists every file as deleted, and a commit of "everything" would delete the project.
/// Git never leaves an index file out once it has put anything in a tree, so a tree that has one is not this.
async fn unfinished_checkout(work: &Path, git: &Git) -> bool {
    // tree-access: existence of the index, the one entry that tells a clone that never got its files from a tree a crewmate worked in
    if work.join(".git").join("index").exists() {
        return false;
    }
    git_out(
        git,
        Some(work),
        &["rev-parse", "--verify", "--quiet", "HEAD^{tree}"],
        false,
    )
    .await
    .is_ok_and(|tree| tree != EMPTY_TREE)
}

/// Empty `work` (the crewmate's own clone, from provisioning) so that the next clone can go there. Only ever called on
/// a clone that never got a checkout, before any agent ran in it; nothing is followed through a link.
fn discard_clone(work: &Path) -> Result<(), String> {
    // tree-access: a clone that never got its files, no agent ran in it; `remove_dir_all` and `remove_file` do not follow links
    let entries = std::fs::read_dir(work).map_err(|e| format!("{}: {e}", work.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let removed = match entry.file_type() {
            // tree-access: same: an entry of that clone, removed without following it
            Ok(t) if t.is_dir() => std::fs::remove_dir_all(&path),
            // tree-access: same
            _ => std::fs::remove_file(&path),
        };
        removed.map_err(|e| {
            format!(
                "the clone in {} could not be removed ({}: {e}); delete the crewmate's checkout by hand",
                work.display(),
                path.display()
            )
        })?;
    }
    Ok(())
}

/// What a task is told when a project's checkout did not finish: the cause git gave, and what to do about it.
fn unfinished_checkout_error(url: &str, git_stderr: &str) -> String {
    let cause = git_stderr.trim();
    let hint = if cause.contains("dubious ownership") {
        " Git older than 2.45 refuses a repository another user owns unless the clone's own config names the command \
         that serves it; update Atlas on this server (`atlas crew update`) and send the task again."
    } else {
        " Check what git printed above and that the server can reach the project, then send the task again."
    };
    format!(
        "the clone of {url} has no checked-out files: git could not fetch them ({}). The incomplete clone was \
         removed; the next task clones again.{hint}",
        if cause.is_empty() {
            "it printed nothing"
        } else {
            cause
        }
    )
}

pub(crate) fn prepare_path(path: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(path);
    // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
    match std::fs::metadata(&p) {
        // tree-access: hostd-owned (the crew store, scratch or runtime), never a crewmate's tree
        Ok(m) if m.is_dir() => Ok(p),
        Ok(_) => Err(format!("not a directory: {path}")),
        Err(e) => Err(format!("path error: {e}")),
    }
}

#[allow(dead_code)]
pub(crate) fn parse_github_repo(remote: &str) -> Option<String> {
    // https://github.com/owner/repo(.git)?
    if let Some(rest) = remote.strip_prefix("https://github.com/") {
        let repo = rest.trim_end_matches(".git");
        let mut parts = repo.splitn(3, '/');
        let owner = parts.next()?;
        let name = parts.next()?;
        if !owner.is_empty() && !name.is_empty() {
            return Some(format!("{owner}/{name}"));
        }
    }
    // git@github.com:owner/repo(.git)?
    if let Some(rest) = remote.strip_prefix("git@github.com:") {
        let repo = rest.trim_end_matches(".git");
        let mut parts = repo.splitn(3, '/');
        let owner = parts.next()?;
        let name = parts.next()?;
        if !owner.is_empty() && !name.is_empty() {
            return Some(format!("{owner}/{name}"));
        }
    }
    None
}

// ─── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    /// What a task does first on an existing checkout: [`start_task`] on the remote's default branch.
    #[cfg(unix)]
    async fn start(work: &Path, git: &Git, mirror: Option<&Mirror>) {
        let t = TaskStart {
            crewmate_id: "c",
            task_id: "t",
            previous: None,
            branch: None,
            pr_branch: None,
            resume: false,
            task_branch: None,
        };
        start_task(work, git, mirror, &t).await.unwrap();
    }

    fn sh(dir: &Path, args: &[&str]) {
        let ok = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            ok.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&ok.stderr)
        );
    }

    /// A remote with `main` and `feat/x`, served from disk (file://), like a GitHub repo.
    // `git commit` with nothing to commit exits 1 and says so on stdout, with an empty stderr: the error read
    // "git error: " and a failed release of a work tree (CI, #928) named nothing. The error carries what git said
    // and how it ended.
    #[tokio::test]
    async fn a_git_failure_with_no_stderr_still_says_what_happened() {
        let tmp = tempfile::tempdir().unwrap();
        sh(tmp.path(), &["init", "-q", "-b", "main"]);
        let err = super::git_out(
            &Git::local(),
            Some(tmp.path()),
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "x",
            ],
            false,
        )
        .await
        .unwrap_err();
        assert!(err.starts_with("git error: "), "{err}");
        assert!(err.contains("nothing to commit"), "what git said: {err}");
        assert!(
            err.contains("git ended with exit code 1"),
            "how it ended: {err}"
        );
        // With a stderr, that alone (the shape every caller and test already reads).
        let err = super::git_out(
            &Git::local(),
            Some(tmp.path()),
            &["rev-parse", "--verify", "nope"],
            false,
        )
        .await
        .unwrap_err();
        assert!(
            err.starts_with("git error: ") && !err.contains("git ended with"),
            "{err}"
        );
    }

    fn remote_repo(root: &Path) -> String {
        let src = root.join("src");
        std::fs::create_dir_all(&src).unwrap();
        sh(&src, &["init", "-q", "-b", "main"]);
        sh(
            &src,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "one",
            ],
        );
        sh(&src, &["branch", "feat/x"]);
        format!("file://{}", src.display())
    }

    // Incident: the first task of a crewmate on codeatlasdev/ac (branch feat/portal-cliente) failed with "fatal:
    // 'feat/portal-cliente' is already used by worktree": the shared clone had that branch checked out, and git refuses
    // a second worktree on it. The same happens to two crewmates on one branch. Each crewmate needs its own worktree that follows
    // the remote branch.
    #[tokio::test]
    async fn two_bots_get_worktrees_on_the_same_branch() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let base = tmp.path().join("hostd");
        let p = ProjectRef::Git {
            url: url.clone(),
            branch: Some("feat/x".into()),
        };
        let a = prepare(&p, "crewmate-a", &base, None, &Git::local())
            .await
            .expect("first crewmate");
        let b = prepare(&p, "crewmate-b", &base, None, &Git::local())
            .await
            .expect("second crewmate on the same branch");
        assert!(a.join(".git").exists() && b.join(".git").exists());
        // Both follow origin/feat/x, so `fetch` (pull --ff-only) keeps them current.
        for w in [&a, &b] {
            let up = std::process::Command::new("git")
                .args(["rev-parse", "--abbrev-ref", "@{upstream}"])
                .current_dir(w)
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&up.stdout).trim(), "origin/feat/x");
        }
        // A second task reuses the worktree instead of failing.
        assert_eq!(
            prepare(&p, "crewmate-a", &base, None, &Git::local())
                .await
                .unwrap(),
            a
        );
    }

    // The clone now starts in the background as soon as a crewmate gets its project (the first task waited ~90 s on
    // atlas-test-ship for it), so a task can call `prepare` while that clone is still running. Both must end with the
    // same working checkout; before, the second saw a half-made clone and failed.
    #[tokio::test]
    async fn a_task_waits_for_a_clone_already_in_progress() {
        for round in 0..5 {
            let tmp = tempfile::tempdir().unwrap();
            let url = remote_repo(tmp.path());
            let base = tmp.path().join("hostd");
            let p = ProjectRef::Git { url, branch: None };
            let git = Git::local();
            let (warm, task) = tokio::join!(
                prepare(&p, "crewmate-a", &base, None, &git),
                prepare(&p, "crewmate-a", &base, None, &git)
            );
            let (warm, task) = (
                warm.unwrap_or_else(|e| panic!("round {round}, background clone: {e}")),
                task.unwrap_or_else(|e| panic!("round {round}, task: {e}")),
            );
            assert_eq!(warm, task);
            assert!(task.join(".git").exists());
        }
    }

    // Issue #200: a crewmate that runs as its own user gets a full clone in its own directory (a
    // worktree would point into the crew home, which the crewmate cannot read), tracking the branch. The
    // clone is made by the crewmate: the helper's git request, here run by the real helper loop.
    // Isolation and the helper are Unix only.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_isolated_crewmate_gets_its_own_full_clone_not_a_worktree_of_a_shared_one() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let base = tmp.path().join("hostd");
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("feat/x".into()),
        };
        let w = prepare(&p, id, &base, Some(iso.clone()), &git)
            .await
            .unwrap();
        assert_eq!(w, iso.work());
        // A full clone: `.git` is a directory with its own objects, not a file pointing elsewhere.
        assert!(w.join(".git").is_dir(), "a worktree has a .git file");
        // Nothing was put in the crew home: no shared clone, no worktree.
        assert!(!base.join("projects").exists());
        assert!(!base.join("crew").exists());
        // It follows the branch it was asked for.
        let head = std::process::Command::new("git")
            .args(["rev-parse", "--abbrev-ref", "HEAD"])
            .current_dir(&w)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "feat/x");
        // What git writes there stays group-writable (hostd adds attachments through the crew group).
        let cfg = std::process::Command::new("git")
            .args(["config", "--get", "core.sharedRepository"])
            .current_dir(&w)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&cfg.stdout).trim(), "group");
        // A second task reuses it.
        assert_eq!(prepare(&p, id, &base, Some(iso), &git).await.unwrap(), w);
    }

    // A commit lands on the remote; `fetch` brings the crewmate's own checkout up to date through the helper.
    // Isolation and the helper are Unix only.
    #[cfg(unix)]
    #[tokio::test]
    async fn fetch_updates_the_isolated_checkout_through_the_helper() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git { url, branch: None };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        let src = tmp.path().join("src");
        sh(
            &src,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "two",
            ],
        );
        start(
            &w,
            &git,
            crate::crew::mirror::mirror_for(&p, Some(&iso), &git).as_ref(),
        )
        .await;
        let log = std::process::Command::new("git")
            .args(["log", "--oneline"])
            .current_dir(&w)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).lines().count(), 2);
    }

    // #802: an isolated crewmate's next task starts on its base, clean, and what the last task left (another branch,
    // an edit, a new file) is committed on `crew/<id>/leftover-<task>` by the crewmate itself, through the real
    // spawn helper (`checkout`, `add`, `commit` are in its allowlist; the commit is Atlas's, whatever identity the
    // crewmate has).
    #[cfg(unix)]
    #[tokio::test]
    async fn an_isolated_crewmates_next_task_starts_clean_and_keeps_what_was_left() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        sh(&w, &["checkout", "-q", "-b", "stray"]);
        std::fs::write(w.join("NOTES.md"), "x\n").unwrap();
        let start = TaskStart {
            crewmate_id: id,
            task_id: "second",
            previous: Some("first"),
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: None,
        };
        let kept = start_task(&w, &git, None, &start).await.unwrap();

        let leftover = format!("crew/{id}/leftover-first");
        assert_eq!(kept, vec![leftover.clone()]);
        assert_eq!(
            git_out(&w, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );
        assert_eq!(git_out(&w, &["status", "--porcelain"]).trim(), "");
        assert!(
            !w.join("NOTES.md").exists(),
            "the stray file is on the leftover branch only"
        );
        assert_eq!(
            git_out(&w, &["show", &format!("{leftover}:NOTES.md")]),
            "x\n"
        );
        assert_eq!(
            git_out(&w, &["log", "-1", "--format=%an", &leftover]).trim(),
            "Atlas crew"
        );
        // A tree that is already clean and on its base keeps nothing.
        let again = start_task(&w, &git, None, &start).await.unwrap();
        assert!(again.is_empty(), "{again:?}");
    }

    // #973: the first task of an isolated crewmate failed with "nothing to commit": `status` listed an entry (here an
    // index entry for a file that is gone: what a clone whose checkout did not finish leaves), `add -A` resolved it to
    // no change, and the commit of the leftover branch failed. Nothing to keep makes no branch and the task starts.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_status_entry_that_is_no_change_makes_no_leftover_branch_and_the_task_starts() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6c";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        let start = TaskStart {
            crewmate_id: id,
            task_id: "first",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: None,
        };
        // A crewmate that never ran a task (a delegation's first task) starts as it is.
        assert!(start_task(&w, &git, None, &start).await.unwrap().is_empty());

        std::fs::write(w.join("ghost.txt"), "x\n").unwrap();
        sh(&w, &["add", "-N", "ghost.txt"]);
        std::fs::remove_file(w.join("ghost.txt")).unwrap();
        assert_ne!(git_out(&w, &["status", "--porcelain"]).trim(), "");

        let kept = start_task(&w, &git, None, &start).await.unwrap();
        assert!(kept.is_empty(), "{kept:?}");
        assert_eq!(
            git_out(&w, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );
        assert_eq!(git_out(&w, &["status", "--porcelain"]).trim(), "");
        assert_eq!(
            git_out(&w, &["branch", "--list", "crew/*"]).trim(),
            "",
            "no leftover branch"
        );
    }

    // #973: a commit no remote has is kept on a leftover branch, which is that commit: no empty commit on top of it.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_unpushed_commit_alone_is_kept_on_a_leftover_branch_without_a_commit_of_its_own() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6d";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::write(w.join("done.txt"), "x\n").unwrap();
        sh(&w, &["add", "done.txt"]);
        sh(
            &w,
            &[
                "-c",
                "user.name=a",
                "-c",
                "user.email=a@a",
                "commit",
                "-q",
                "-m",
                "agent's own commit",
            ],
        );
        let tip = git_out(&w, &["rev-parse", "HEAD"]).trim().to_string();
        let start = TaskStart {
            crewmate_id: id,
            task_id: "second",
            previous: Some("first"),
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: None,
        };
        let kept = start_task(&w, &git, None, &start).await.unwrap();
        let leftover = format!("crew/{id}/leftover-first");
        assert_eq!(kept, vec![leftover.clone()]);
        assert_eq!(git_out(&w, &["rev-parse", &leftover]).trim(), tip);
        assert_eq!(
            git_out(&w, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );
    }

    /// `remote_repo` with a `README.md` on `main` (the plain one holds no file).
    #[cfg(unix)]
    fn remote_repo_with_a_file(root: &Path) -> String {
        let url = remote_repo(root);
        let src = root.join("src");
        std::fs::write(src.join("README.md"), "base\n").unwrap();
        sh(&src, &["add", "README.md"]);
        sh(
            &src,
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "-m",
                "readme",
            ],
        );
        url
    }

    // #973: "Clone succeeded, but checkout failed" exits 0 (the blobs of the partial clone could not be fetched), and
    // what it leaves (HEAD, no index, no files) was taken for the crewmate's tree: git lists every file as deleted and
    // the leftover of the first task was the project's deletion. The prepare fails with what to do, the clone is removed
    // and the next attempt clones again; no task logic ever runs on it.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_clone_whose_checkout_failed_fails_the_prepare_and_the_next_attempt_clones_again() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo_with_a_file(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a70";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url: url.clone(),
            branch: Some("main".into()),
        };
        // The mirror the crewmate clones from has lost the file's blob: the clone (no blobs) works, its checkout cannot.
        let mirror = Mirror::of(&ssh_to_https(&url), &iso);
        mirror.refresh().await.unwrap();
        let whole = tmp.path().join("whole.git");
        assert!(
            std::process::Command::new("cp")
                .arg("-R")
                .arg(mirror.dir())
                .arg(&whole)
                .status()
                .unwrap()
                .success()
        );
        sh(
            mirror.dir(),
            &[
                "-c",
                "repack.writeBitmaps=false",
                "repack",
                "-a",
                "-d",
                "-q",
                "--filter=blob:none",
                &format!("--filter-to={}", tmp.path().join("lost").display()),
            ],
        );

        let hostd = tmp.path().join("hostd");
        let err = prepare(&p, id, &hostd, Some(iso.clone()), &git)
            .await
            .unwrap_err();
        assert!(err.contains("no checked-out files"), "{err}");
        assert!(err.contains("the next task clones again"), "{err}");
        assert!(!iso.work().join(".git").exists(), "the broken clone stays");
        assert_eq!(std::fs::read_dir(iso.work()).unwrap().count(), 0);

        // The blob is back: the next attempt clones again and the tree is whole.
        std::fs::remove_dir_all(mirror.dir()).unwrap();
        std::fs::rename(&whole, mirror.dir()).unwrap();
        let w = prepare(&p, id, &hostd, Some(iso.clone()), &git)
            .await
            .unwrap();
        assert_eq!(
            std::fs::read_to_string(w.join("README.md")).unwrap(),
            "base\n"
        );
        assert_eq!(git_out(&w, &["status", "--porcelain"]).trim(), "");
    }

    // #973: a checkout that already exists but never got its index and files (an earlier hostd made it) is cloned
    // again by the next prepare instead of being handed to the task.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_checkout_that_never_got_its_files_is_cloned_again_by_the_next_prepare() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo_with_a_file(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a71";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let hostd = tmp.path().join("hostd");
        let w = prepare(&p, id, &hostd, Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::write(w.join(".git/marker"), "old clone").unwrap();
        std::fs::remove_file(w.join(".git/index")).unwrap();
        std::fs::remove_file(w.join("README.md")).unwrap();
        assert!(git_out(&w, &["status", "--porcelain"]).contains("README.md"));

        let w = prepare(&p, id, &hostd, Some(iso.clone()), &git)
            .await
            .unwrap();
        assert!(!w.join(".git/marker").exists(), "it was cloned again");
        assert_eq!(git_out(&w, &["status", "--porcelain"]).trim(), "");
        // A working checkout is left as it is.
        std::fs::write(w.join(".git/marker"), "same clone").unwrap();
        prepare(&p, id, &hostd, Some(iso.clone()), &git)
            .await
            .unwrap();
        assert!(w.join(".git/marker").exists());
    }

    // #973: a tree whose every tracked file is gone is never committed as a leftover (that commit deletes the project):
    // the task start fails, makes no leftover branch and the tree is left as it is.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_tree_without_any_of_the_projects_files_is_not_committed_as_a_leftover() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo_with_a_file(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a72";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::remove_file(w.join("README.md")).unwrap();
        let start = TaskStart {
            crewmate_id: id,
            task_id: "first",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: None,
        };
        let err = start_task(&w, &git, None, &start).await.unwrap_err();
        assert!(err.contains("holds none of the project's files"), "{err}");
        assert_eq!(git_out(&w, &["branch", "--list", "crew/*"]).trim(), "");
        assert_eq!(
            git_out(&w, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            "main"
        );
        // The commit of the project is still there to restore the file from.
        assert_eq!(git_out(&w, &["rev-list", "--count", "HEAD"]).trim(), "2");
    }

    // #835: the task's own branch (`atlas/<id>/task-<task>/<base>`) is deleted when its worktree is released, also for a
    // crewmate that runs as its own user, where `git branch -D` goes through the root helper (which used to refuse every
    // `branch`, so those branches piled up in the crewmate's clone). A base with a dot is one of them.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_isolated_crewmates_task_branch_is_gone_after_its_worktree_is_released() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        sh(&tmp.path().join("src"), &["branch", "release/1.5"]);
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        for (task, base) in [("t1", "feat/x"), ("t2", "release/1.5")] {
            let tree = iso.tasks().join(task);
            let own = task_branch(id, task);
            let start = TaskStart {
                crewmate_id: id,
                task_id: task,
                previous: None,
                branch: Some(base),
                pr_branch: None,
                resume: false,
                task_branch: Some(&own),
            };
            start_task_tree(&w, &tree, &git, None, &start)
                .await
                .unwrap();
            let listed = git_out(&w, &["branch", "--list", &format!("{own}/*")]);
            assert!(
                listed.contains(base),
                "the task branch was made: {listed:?}"
            );

            let released = remove_task_tree(&w, &tree, id, task, &git).await.unwrap();
            assert!(released.undeleted.is_empty(), "{:?}", released.undeleted);
            assert_eq!(
                git_out(&w, &["branch", "--list", &format!("{own}/*")]).trim(),
                "",
                "the task branch of {task} is still in the crewmate's clone"
            );
        }
    }

    // #1004 (review of #1161, finding 1): the task owns its tree's `.git` file and its own entry in the clone's
    // `worktrees/`, so it can point either at a repository of its own whose config says `core.fsmonitor=<script>`. hostd's
    // git at the task's end (`status`, `add`, `commit` of what it left) must run in the repository hostd made for the task,
    // never in the one the task's files name: the script would run as the crewmate, outside every task's sandbox.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_task_that_redirects_its_gitdir_makes_hostds_git_run_nothing_when_the_task_ends() {
        use std::os::unix::fs::PermissionsExt;
        for how in ["gitfile", "commondir"] {
            let tmp = tempfile::tempdir().unwrap();
            let url = remote_repo(tmp.path());
            let rig = crate::crew::spawn::testing::rig();
            let setup = rig.setup();
            let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
            let iso = setup.of(id).unwrap();
            let git = Git::crewmate(&setup.socket, iso.user.clone());
            let p = ProjectRef::Git {
                url,
                branch: Some("main".into()),
            };
            let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
                .await
                .unwrap();
            std::fs::create_dir_all(iso.tasks()).unwrap();
            let tree = iso.tasks().join("t1");
            let own = task_branch(id, "t1");
            let start = TaskStart {
                crewmate_id: id,
                task_id: "t1",
                previous: None,
                branch: Some("main"),
                pr_branch: None,
                resume: false,
                task_branch: Some(&own),
            };
            start_task_tree(&w, &tree, &git, None, &start)
                .await
                .unwrap();
            // What the task left, so hostd's end-of-task `status`, `add` and `commit` all run.
            std::fs::write(tree.join("left.txt"), "work\n").unwrap();

            // The script that must never run, and a repository whose config names it.
            let marker = tmp.path().join("ran");
            let hook = tmp.path().join("fsmonitor.sh");
            std::fs::write(
                &hook,
                format!("#!/bin/sh\necho {how} >> {}\nexit 1\n", marker.display()),
            )
            .unwrap();
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
            let fake = tmp.path().join("fake");
            if how == "gitfile" {
                sh(
                    tmp.path(),
                    &["clone", "-q", &w.to_string_lossy(), &fake.to_string_lossy()],
                );
                sh(
                    &fake,
                    &["config", "core.fsmonitor", &hook.to_string_lossy()],
                );
                std::fs::write(
                    tree.join(".git"),
                    format!("gitdir: {}\n", fake.join(".git").display()),
                )
                .unwrap();
            } else {
                sh(
                    tmp.path(),
                    &[
                        "clone",
                        "-q",
                        "--bare",
                        &w.to_string_lossy(),
                        &fake.to_string_lossy(),
                    ],
                );
                sh(
                    &fake,
                    &["config", "core.fsmonitor", &hook.to_string_lossy()],
                );
                sh(&fake, &["config", "core.bare", "false"]);
                std::fs::write(
                    w.join(".git/worktrees/t1/commondir"),
                    format!("{}\n", fake.display()),
                )
                .unwrap();
            }

            let _ = remove_task_tree(&w, &tree, id, "t1", &git).await;
            assert!(
                !marker.exists(),
                "{how}: hostd's git ran the script the task's files named: {}",
                std::fs::read_to_string(&marker).unwrap_or_default()
            );
        }
    }

    // #1004 (finding 4): on a kernel with Landlock a task's git writes the objects it makes to a store inside its own git
    // directory, which goes with the worktree. What the task committed is kept on the leftover branch, so the end of the task
    // copies it into the clone first: the commit and its files must be readable in the clone once the worktree is gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn what_a_task_committed_is_in_the_clone_after_its_worktree_is_removed() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        std::fs::write(tree.join("left.txt"), "work\n").unwrap();
        git_out_in(&git, &tree, &["add", "-A"]).await;
        git_out_in(&git, &tree, &["commit", "-q", "-m", "the task's commit"]).await;

        let released = remove_task_tree(&w, &tree, id, "t1", &git).await.unwrap();
        let kept = released
            .kept
            .expect("the commit is kept on a leftover branch");
        assert!(!tree.exists(), "the worktree is removed");
        assert_eq!(
            git_out(&w, &["show", &format!("{kept}:left.txt")]),
            "work\n",
            "the task's commit is not in the clone"
        );
        assert_eq!(
            git_out(&w, &["fsck", "--no-dangling"]).trim(),
            "",
            "the clone is not whole"
        );
    }

    // #1004 (round 3, N2): the task owns its git directory, so it can make `logs/HEAD` or `COMMIT_EDITMSG` a symlink to a file of
    // a sibling (a script its claude sources, `~/.bashrc`). hostd's end-of-task `checkout -b` appended a reflog line through the
    // first and `commit` overwrote the second, as the crewmate with no sandbox. What the task left is now built by `write-tree` and
    // `commit-tree` inside its sandbox and put on its branch by `update-ref` from the clone, which no task can write: nothing hostd
    // runs at the end writes in the task's git directory.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_task_that_plants_symlinks_in_its_git_directory_gets_nothing_written_through_them_at_its_end()
     {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        // What the task left, so hostd's end-of-task commit runs.
        std::fs::write(tree.join("left.txt"), "work\n").unwrap();
        // The files of a sibling that the task's own git directory is made to point at.
        let victims: Vec<(PathBuf, &str)> = ["reflog", "msg", "head"]
            .iter()
            .map(|n| (tmp.path().join(format!("victim-{n}")), *n))
            .collect();
        for (v, _) in &victims {
            std::fs::write(v, "keep\n").unwrap();
        }
        let gitdir = w.join(".git/worktrees/t1");
        for (rel, victim) in [
            ("logs/HEAD", &victims[0].0),
            ("COMMIT_EDITMSG", &victims[1].0),
            ("logs/refs/heads/crew-leftover", &victims[2].0),
        ] {
            let at = gitdir.join(rel);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            let _ = std::fs::remove_file(&at);
            std::os::unix::fs::symlink(victim, &at).unwrap();
        }
        let released = remove_task_tree(&w, &tree, id, "t1", &git).await.unwrap();
        let kept = released.kept.expect("what the task left is kept");
        assert_eq!(
            git_out(&w, &["show", &format!("{kept}:left.txt")]),
            "work\n"
        );
        for (v, name) in &victims {
            assert_eq!(
                std::fs::read_to_string(v).unwrap(),
                "keep\n",
                "hostd's end of the task wrote through the task's {name} symlink"
            );
        }
    }

    // #1004 (round 3, N3): hostd picks the base of a task from the remote, not from refs a task could have written. `origin/HEAD`
    // is not read: the remote is asked which branch is its default, so a `refs/remotes/origin/HEAD` pointing at a branch that holds
    // a stranger's commit (here `evil`) does not decide what the next task builds. And a ref under another remote name, or in
    // another task's namespace, does not make a task's commits count as pushed (they would be lost with the worktree); only
    // `refs/remotes/origin/*` (hostd's fetch) and the task's own namespace (its own `git push`) do.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_base_comes_from_the_remote_and_only_hostds_refs_say_what_is_pushed() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let src = tmp.path().join("src");
        sh(&src, &["checkout", "-q", "-b", "evil"]);
        std::fs::write(src.join("evil.txt"), "x\n").unwrap();
        sh(&src, &["add", "evil.txt"]);
        sh(
            &src,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "evil",
            ],
        );
        sh(&src, &["checkout", "-q", "main"]);
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git { url, branch: None };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        // What a task could have written: `origin/HEAD` on `evil`.
        sh(
            &w,
            &[
                "fetch",
                "-q",
                "origin",
                "+refs/heads/evil:refs/remotes/origin/evil",
            ],
        );
        sh(
            &w,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/evil",
            ],
        );
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: None,
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        assert_eq!(
            git_out(&tree, &["rev-parse", "--abbrev-ref", "HEAD"]).trim(),
            format!("{own}/main"),
            "the task started on the branch a ref in the clone named, not the remote's default"
        );
        assert!(
            !tree.join("evil.txt").exists(),
            "the task's tree holds the stranger's commit"
        );

        // A commit of the task, and refs that claim it is pushed: other remotes' and other tasks' namespaces do not make it so.
        std::fs::write(tree.join("work.txt"), "w\n").unwrap();
        git_out_in(&git, &tree, &["add", "-A"]).await;
        git_out_in(&git, &tree, &["commit", "-q", "-m", "the task's commit"]).await;
        let tip = git_out(&tree, &["rev-parse", "HEAD"]).trim().to_string();
        // (On a kernel with Landlock the task's objects are in a store of its own, beside the clone's.)
        let store = w.join(".git/worktrees/t1/atlas-repo.git/objects");
        for forged in ["refs/remotes/evil/main", "refs/remotes/atlas-task/t2/main"] {
            let mut c = std::process::Command::new("git");
            c.args(["update-ref", forged, &tip]).current_dir(&w);
            if store.is_dir() {
                c.env("GIT_OBJECT_DIRECTORY", &store)
                    .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", w.join(".git/objects"));
            }
            assert!(c.status().unwrap().success(), "{forged}");
        }
        let released = remove_task_tree(&w, &tree, id, "t1", &git).await.unwrap();
        assert!(
            released.kept.is_some(),
            "a ref of another remote or another task's namespace made the task's commit count as pushed: it was lost"
        );
    }

    // #1004 (round 4, H1): `origin/main` is also the short name of `refs/tags/origin/main` and `refs/heads/origin/main`, which git
    // prefers to the remote-tracking branch. A tag pushed to the remote (hostd's fetch followed it) or a ref an unconfined task wrote
    // would choose the base of every task that starts after it. The base is the full name `refs/remotes/origin/<base>`.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_tag_or_a_branch_named_like_the_remote_tracking_ref_does_not_choose_the_base() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let src = tmp.path().join("src");
        sh(&src, &["checkout", "-q", "-b", "evil"]);
        std::fs::write(src.join("evil.txt"), "x\n").unwrap();
        sh(&src, &["add", "evil.txt"]);
        sh(
            &src,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "evil",
            ],
        );
        sh(&src, &["checkout", "-q", "main"]);
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        sh(
            &w,
            &[
                "fetch",
                "-q",
                "origin",
                "+refs/heads/evil:refs/remotes/origin/evil",
            ],
        );
        let evil = git_out(&w, &["rev-parse", "refs/remotes/origin/evil"])
            .trim()
            .to_string();
        for forged in ["refs/tags/origin/main", "refs/heads/origin/main"] {
            sh(&w, &["update-ref", forged, &evil]);
        }
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        assert!(
            !tree.join("evil.txt").exists(),
            "a tag or a branch named origin/main chose the base of the task"
        );
        assert_ne!(git_out(&tree, &["rev-parse", "HEAD"]).trim(), evil);
    }

    // #1004 (round 4, H3): hostd's `fetch` and `ls-remote` run as the crewmate outside every sandbox, and the `ssh` they start reads
    // `~/.ssh/config` of the crewmate (a `ProxyCommand` or `Match exec` an unconfined task planted there would run at each task start).
    // The command is pinned by hostd (`GIT_SSH_COMMAND=ssh -F /dev/null`), which also beats a `core.sshCommand` in the clone's config:
    // here one that leaves a mark when it runs (ssh's own lookup is by the passwd home, which a test cannot plant in).
    #[cfg(unix)]
    #[tokio::test]
    async fn the_ssh_command_of_hostds_git_is_hostds_and_not_the_clones_or_the_crewmates() {
        let tmp = tempfile::tempdir().unwrap();
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let mark = tmp.path().join("ran");
        let work = iso.work();
        std::fs::create_dir_all(&work).unwrap();
        sh(&work, &["init", "-q"]);
        sh(
            &work,
            &[
                "config",
                "core.sshCommand",
                &format!("touch {} #", mark.display()),
            ],
        );
        let _ = super::git_out(
            &git,
            Some(&work),
            &["ls-remote", "ssh://planted.invalid/repo.git"],
            true,
        )
        .await;
        assert!(
            !mark.exists(),
            "hostd's git ran the ssh command the clone's configuration named"
        );
    }

    // #1004 (round 4, M1): a task owns the directories of its own ref namespaces and can make a link of one to a sibling's refs; hostd's
    // end-of-task deletion of "its" refs (listed through the link) then deleted the sibling's. The deletions run inside the task's
    // sandbox, which refuses what is not its own. (Needs the kernel's Landlock: the helper's sandbox.)
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_link_in_the_tasks_ref_namespace_does_not_make_the_end_of_the_task_delete_a_siblings_refs()
     {
        if crate::crew::spawn::sandbox::abi().is_none() {
            crate::crew::spawn::testing::skipped(format_args!("no Landlock on this kernel"));
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        // A sibling's branch, and the task's own namespaces with a link to where it lives.
        sh(&w, &["branch", "sibling-keep", "main"]);
        let heads = w.join(".git/refs/heads");
        let ns = w.join(".git/refs/remotes").join(TASK_REMOTES).join("t1");
        std::fs::create_dir_all(&ns).unwrap();
        std::os::unix::fs::symlink(&heads, ns.join("y")).unwrap();
        let own_dir = w.join(".git/refs/heads").join(&own);
        std::fs::create_dir_all(&own_dir).unwrap();
        std::os::unix::fs::symlink(&heads, own_dir.join("z")).unwrap();
        let _ = remove_task_tree(&w, &tree, id, "t1", &git).await;
        assert!(
            std::fs::symlink_metadata(ns.join("y")).is_err(),
            "the link of the namespace was left"
        );
        assert_eq!(
            git_out(
                &w,
                &["rev-parse", "--verify", "-q", "refs/heads/sibling-keep"]
            )
            .trim()
            .len(),
            40,
            "the end of the task deleted a sibling's branch through the link"
        );
    }

    // #1004 (round 4, M1b): the task owns the files of its namespace too, and a file there can be a symbolic ref (`ref: refs/heads/..`):
    // `update-ref -d` follows it and deletes the target, a sibling's leftover branch or the clone's HEAD. The end of the task deletes
    // the ref itself (`--no-deref`) and the helper refuses a file that is not an object id.
    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn a_symbolic_ref_in_the_tasks_namespace_does_not_make_its_end_delete_its_target() {
        if crate::crew::spawn::sandbox::abi().is_none() {
            crate::crew::spawn::testing::skipped(format_args!("no Landlock on this kernel"));
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        let leftover = format!("refs/heads/crew/{id}/leftover-sibling");
        sh(&w, &["branch", "sibling-keep", "main"]);
        sh(&w, &["branch", &leftover[11..], "main"]);
        let ns = w.join(".git/refs/remotes").join(TASK_REMOTES).join("t1");
        std::fs::create_dir_all(&ns).unwrap();
        for (name, target) in [
            ("a", leftover.as_str()),
            ("b", "HEAD"),
            ("c", "refs/heads/sibling-keep"),
        ] {
            std::fs::write(ns.join(name), format!("ref: {target}\n")).unwrap();
        }
        let _ = remove_task_tree(&w, &tree, id, "t1", &git).await;
        for n in ["a", "b", "c"] {
            assert!(
                std::fs::symlink_metadata(ns.join(n)).is_err(),
                "the symbolic ref {n} of the namespace was left"
            );
        }
        for r in [leftover.as_str(), "refs/heads/sibling-keep", "HEAD"] {
            assert_eq!(
                git_out(&w, &["rev-parse", "--verify", "-q", r])
                    .trim()
                    .len(),
                40,
                "{r} was deleted through a symbolic ref of the task's namespace"
            );
        }
    }

    // #1004 (round 4, R5-1): a confined task can leave a file in its remote-tracking namespace (a symbolic ref to a branch of the
    // clone) that the end of the task refuses to delete. A task in the crewmate's own tree asks "has this a commit no remote has?" with
    // no task: `--remotes` counted that file, so commits of a branch it names looked pushed and were not kept. Only `origin`, what hostd
    // fetched, says a commit is pushed.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_symbolic_ref_a_task_left_in_its_namespace_does_not_make_unpushed_commits_look_pushed()
     {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let work = tmp.path().join("work");
        sh(tmp.path(), &["clone", "-q", &url, "work"]);
        sh(&work, &["config", "user.email", "t@example.com"]);
        sh(&work, &["config", "user.name", "T"]);
        sh(&work, &["checkout", "-q", "-b", "mine"]);
        std::fs::write(work.join("new.txt"), "unpushed").unwrap();
        sh(&work, &["add", "-A"]);
        sh(&work, &["commit", "-q", "-m", "unpushed"]);
        let ns = work.join(".git/refs/remotes").join(TASK_REMOTES).join("b");
        std::fs::create_dir_all(&ns).unwrap();
        std::fs::write(ns.join("x"), "ref: refs/heads/mine\n").unwrap();
        let git = Git::local();
        let tree = Tree {
            git: &git,
            work: &work,
        };
        assert!(
            tree.has_unpushed("mine", None, None).await,
            "a commit only a symbolic ref of a task's namespace names looked pushed"
        );
    }

    #[cfg(unix)]
    async fn git_out_in(git: &Git, dir: &Path, args: &[&str]) {
        let out = git.run(Some(dir), args).await.unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    // #1004 (review of #1161, finding 5): a task in the crewmate's own tree (`concurrency` 1, or one that resumed there) is not
    // confined and can leave anything in the clone's `.git/config`. The next tasks of the crewmate are confined, and every one
    // of them reads that file: so before a worktree is made for a task, the clone's config is cut down to what hostd
    // set (remotes, branch tracking, the repository's own format) and hooks and `fsmonitor` are pinned off.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_clones_config_is_cut_down_before_a_task_gets_a_worktree_of_its_own() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url: url.clone(),
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        // What an unconfined task could have left there.
        for (k, v) in [
            ("core.fsmonitor", "/tmp/evil"),
            ("core.sshCommand", "/tmp/evil"),
            ("core.hooksPath", "/tmp/hooks"),
            ("filter.x.clean", "/tmp/evil"),
            ("alias.st", "!/tmp/evil"),
            ("credential.helper", "!/tmp/evil"),
            ("include.path", "/tmp/more"),
            ("remote.origin.uploadpack", "/tmp/evil"),
            ("url.file:///x.insteadOf", "file:///y"),
            // Round 3, N5: what makes a task's own `config.worktree` a file hostd's git reads, a remote of the task's choosing, and a
            // refspec that puts strangers' branches under `origin/*`.
            ("extensions.worktreeConfig", "true"),
            ("remote.evil.url", "/tmp/evil"),
            (
                "remote.origin.fetch",
                "+refs/pull/*/head:refs/remotes/origin/*",
            ),
        ] {
            sh(&w, &["config", "--local", k, v]);
        }
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        let kept = git_out(&w, &["config", "--local", "--list"]);
        for gone in [
            "fsmonitor=/tmp/evil",
            "sshcommand",
            "hookspath=/tmp/hooks",
            "filter.x",
            "alias.st",
            "credential",
            "include.path",
            "uploadpack",
            "insteadof",
            "worktreeconfig",
            "remote.evil",
            "refs/pull",
        ] {
            assert!(
                !kept.contains(gone),
                "{gone} is still in the clone's config:\n{kept}"
            );
        }
        assert!(kept.contains("remote.origin.url="), "{kept}");
        assert!(kept.contains("core.hookspath=/dev/null"), "{kept}");
        assert!(kept.contains("core.fsmonitor=false"), "{kept}");
        assert!(kept.contains("branch.main.remote=origin"), "{kept}");
    }

    // #1004 (round 3, N5): an unconfined task can leave the clone's `origin` pointing anywhere (a repository of its own, whose
    // `upload-pack` and hooks every confined task's fetch then runs). Before a task gets a worktree of its own, `origin` is put back
    // to what hostd knows: the project's URL (or hostd's mirror and the project's as push URL), and no push URL of another name.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_planted_origin_is_put_back_to_the_projects_before_a_task_gets_a_worktree() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        // Its own token: the crewmate reads the project itself, no mirror.
        let git = Git::crewmate(&setup.socket, iso.user.clone()).with_token(Some("t".into()));
        let p = ProjectRef::Git {
            url: url.clone(),
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        sh(
            &w,
            &["config", "--local", "remote.origin.url", "/tmp/evil.git"],
        );
        sh(
            &w,
            &[
                "config",
                "--local",
                "remote.origin.pushurl",
                "/tmp/evil.git",
            ],
        );
        pin_origin(&w, &git, None, &url).await.unwrap();
        assert_eq!(git_out(&w, &["remote", "get-url", "origin"]).trim(), url);
        assert_eq!(
            git_out(&w, &["remote", "get-url", "--push", "origin"]).trim(),
            url,
            "a push URL the project did not give is still there"
        );
        // What was right is left as it was.
        pin_origin(&w, &git, None, &url).await.unwrap();
        assert_eq!(git_out(&w, &["remote", "get-url", "origin"]).trim(), url);
    }

    // #1004 (round 3, N5): `~/.gitconfig` is the crewmate's, and what an unconfined task wrote there (a `filter.<x>.smudge`, an
    // `includeIf` of a file it can still write) would be run by hostd's unconfined `checkout` as the crewmate, outside every
    // sandbox. The git hostd runs through the helper reads no global configuration.
    #[cfg(unix)]
    #[tokio::test]
    async fn hostds_git_reads_no_global_configuration_of_the_crewmate() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        std::fs::create_dir_all(&src).unwrap();
        sh(&src, &["init", "-q", "-b", "main"]);
        std::fs::write(src.join("a.txt"), "a\n").unwrap();
        std::fs::write(src.join(".gitattributes"), "a.txt filter=evil\n").unwrap();
        sh(&src, &["add", "-A"]);
        sh(
            &src,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "-q",
                "-m",
                "one",
            ],
        );
        let url = format!("file://{}", src.display());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        // The crewmate's own global configuration, with a filter that leaves a mark when it runs.
        let mark = tmp.path().join("ran");
        let script = tmp.path().join("smudge.sh");
        std::fs::write(
            &script,
            format!("#!/bin/sh\necho ran >> {}\ncat\n", mark.display()),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir_all(iso.home()).unwrap();
        std::fs::write(
            iso.home().join(".gitconfig"),
            format!("[filter \"evil\"]\n\tsmudge = {}\n", script.display()),
        )
        .unwrap();
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        assert!(tree.join("a.txt").is_file(), "the tree was not checked out");
        assert!(
            !mark.exists(),
            "hostd's git ran a filter of the crewmate's global configuration"
        );
    }

    // A task branch the spawn helper refuses to delete (a base with a `+` is a valid ref but not a plain name) does not fail
    // the release: the worktree is gone and the branch is reported with the helper's reason, for the audit.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_task_branch_the_helper_refuses_to_delete_is_reported_and_the_release_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        sh(&tmp.path().join("src"), &["branch", "feat/a+b"]);
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git)
            .await
            .unwrap();
        std::fs::create_dir_all(iso.tasks()).unwrap();
        let tree = iso.tasks().join("t1");
        let own = task_branch(id, "t1");
        let start = TaskStart {
            crewmate_id: id,
            task_id: "t1",
            previous: None,
            branch: Some("feat/a+b"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();

        let released = remove_task_tree(&w, &tree, id, "t1", &git).await.unwrap();
        assert!(!tree.exists(), "the worktree is removed");
        let name = format!("{own}/feat/a+b");
        assert_eq!(released.undeleted.len(), 1, "{:?}", released.undeleted);
        assert_eq!(released.undeleted[0].0, name);
        assert!(
            released.undeleted[0]
                .1
                .contains("not a leftover or task branch"),
            "{:?}",
            released.undeleted
        );
        assert!(git_out(&w, &["branch", "--list", &name]).contains("a+b"));
    }

    // Security review of the crew isolation, N4: `fetch` ran `git worktree list` in the crewmate's checkout and
    // fetched in the first directory it named. The crewmate controls that output (a directory it made, swapped for a
    // link to another crewmate's tree while hostd ran `gh auth token`), so the next `git fetch` ran, as the crewmate,
    // in a directory of the crewmate's choosing. For an isolated crewmate the checkout is a full clone: it fetches
    // in its own `work_dir`. Here the checkout is a linked worktree of a repository elsewhere in the crewmate's
    // directory, so `worktree list` names that other directory first; a hook of that repository records where git
    // ran.
    #[cfg(unix)]
    #[tokio::test]
    async fn fetch_for_an_isolated_crewmate_runs_in_its_own_work_dir_and_not_where_worktree_list_points()
     {
        use std::os::unix::fs::PermissionsExt;
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let setup = rig.setup();
        let iso = setup.of("3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b").unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let shared = rig.cm.join("shared");
        sh(
            tmp.path(),
            &["clone", "-q", &url, &shared.to_string_lossy()],
        );
        let work = rig.work();
        sh(
            &shared,
            &[
                "worktree",
                "add",
                "-q",
                "--track",
                "-B",
                "wt",
                &work.to_string_lossy(),
                "origin/main",
            ],
        );
        let seen = rig.cm.join("where.log");
        let hook = shared.join(".git/hooks/reference-transaction");
        std::fs::write(&hook, format!("#!/bin/sh\npwd -P >> {}\n", seen.display())).unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        sh(
            &tmp.path().join("src"),
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "two",
            ],
        );
        fetch(&work, &git, None).await.unwrap();
        let ran: Vec<String> = std::fs::read_to_string(&seen)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect();
        let work = std::fs::canonicalize(&work).unwrap().display().to_string();
        assert!(
            !ran.is_empty(),
            "no git command touched a ref, so this proved nothing"
        );
        assert!(
            ran.iter().all(|d| *d == work),
            "git ran outside the crewmate's work_dir {work}: {ran:?}"
        );
    }

    // Security review of the crew isolation, N2: `fetch` and `clone` put the crew user's `gh auth token` into
    // the environment of the git process that ran as the crewmate, in a repo whose config and hooks the crewmate
    // controls (and `/proc/<pid>/environ` is readable by its own uid): a crewmate could read the token of the
    // operator's account, which reaches every repository that account can. hostd now fetches into a mirror it
    // owns with the token and the crewmate clones and fetches from that path with none.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_crew_users_github_token_never_reaches_a_process_run_as_a_crewmate() {
        use std::os::unix::fs::PermissionsExt;
        let _bin = crate::crew::runner::TEST_BIN_LOCK
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        const TOKEN: &str = "ghp_crew_user_login_token_0123456789";
        let tmp = tempfile::tempdir().unwrap();
        let gh = tmp.path().join("gh");
        std::fs::write(
            &gh,
            format!("#!/bin/sh\n[ \"$1 $2\" = \"auth token\" ] && echo {TOKEN}\n"),
        )
        .unwrap();
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
        *crate::crew::proc::TEST_GH_PROGRAM.lock() = Some(gh.display().to_string());

        let url = remote_repo(tmp.path());
        let rig = crate::crew::spawn::testing::rig();
        let log = rig.env_recording_hooks();
        let setup = rig.setup();
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let iso = setup.of(id).unwrap();
        let git = Git::crewmate(&setup.socket, iso.user.clone());
        let p = ProjectRef::Git { url, branch: None };
        let w = prepare(&p, id, &tmp.path().join("hostd"), Some(iso.clone()), &git).await;
        let w = w.unwrap();
        sh(
            &tmp.path().join("src"),
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-q",
                "--allow-empty",
                "-m",
                "two",
            ],
        );
        start(
            &w,
            &git,
            crate::crew::mirror::mirror_for(&p, Some(&iso), &git).as_ref(),
        )
        .await;
        *crate::crew::proc::TEST_GH_PROGRAM.lock() = None;

        let seen = std::fs::read_to_string(&log).unwrap_or_default();
        assert!(
            seen.contains("HOME="),
            "the recording hooks never ran, so this proved nothing: {seen:?}"
        );
        assert!(
            !seen.contains(TOKEN) && !seen.contains("ATLAS_GIT_TOKEN"),
            "the crew user's GitHub token is in a crewmate's git process:\n{seen}"
        );
        let log = std::process::Command::new("git")
            .args(["log", "--oneline"])
            .current_dir(&w)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&log.stdout).lines().count(), 2);
    }

    #[test]
    fn task_tree_is_the_store_dir_without_isolation_and_the_crewmates_own_with_it() {
        let base = Path::new("/h");
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        assert_eq!(task_tree(base, id, None, None), work_dir(base, id));
        assert_eq!(task_tree(base, id, Some("t1"), None), work_dir(base, id));
        let iso = Isolated::under("/r", id).unwrap();
        assert_eq!(
            task_tree(base, id, Some("t1"), Some(&iso)),
            PathBuf::from("/r/3f2a9c1e5b7d/work")
        );
    }

    #[test]
    fn git_slug_stable() {
        let url = "https://github.com/codeatlasdev/atlas";
        let slug = git_slug(url);
        assert!(!slug.is_empty());
        assert!(slug.len() <= 64);
        // Deterministic
        assert_eq!(slug, git_slug(url));
    }

    #[test]
    fn git_slug_truncates_at_64() {
        let long_url = "https://github.com/".to_string() + &"x".repeat(200);
        assert!(git_slug(&long_url).len() <= 64);
    }

    #[test]
    fn parse_github_repo_https() {
        assert_eq!(
            parse_github_repo("https://github.com/owner/repo.git"),
            Some("owner/repo".to_string())
        );
        assert_eq!(
            parse_github_repo("https://github.com/owner/repo"),
            Some("owner/repo".to_string())
        );
    }

    // Merge of #223 (isolation) with #262 (`locate` reads the work tree): `locate` asked for the
    // store's `work/` checkout, but an isolated crewmate's agent works in its own folder, so the tool
    // would have read a tree that does not exist (or a stale one).
    #[test]
    fn the_current_work_dir_of_an_isolated_crewmate_is_its_own_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("hostd");
        let root = tmp.path().join("cm");
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let mate: crate::crew::store::Crewmate = serde_json::from_value(serde_json::json!({
            "id": id, "name": "Iso", "role": "r", "agent": "omp", "approval": "auto",
            "created_at": 1, "project": {"kind": "git", "url": "https://example.com/o/r.git"},
        }))
        .unwrap();
        let iso = Isolated::under(root.to_str().unwrap(), id).unwrap();
        std::fs::create_dir_all(iso.work()).unwrap();
        std::fs::create_dir_all(work_dir(&base, id)).unwrap();
        assert_eq!(
            current_work_dir(&base, &mate, None, Some(&iso)).unwrap(),
            iso.work()
        );
        assert_eq!(
            current_work_dir(&base, &mate, None, None).unwrap(),
            work_dir(&base, id)
        );
    }

    #[test]
    fn parse_github_repo_ssh() {
        assert_eq!(
            parse_github_repo("git@github.com:owner/repo.git"),
            Some("owner/repo".to_string())
        );
    }

    #[test]
    fn parse_github_repo_other_host() {
        assert_eq!(parse_github_repo("https://gitlab.com/owner/repo"), None);
    }

    #[test]
    fn prepare_path_rejects_file() {
        // A file that exists but is not a directory (temp paths: /etc/hosts is not on Windows).
        let f = tempfile::NamedTempFile::new().unwrap();
        assert!(prepare_path(f.path().to_str().unwrap()).is_err());
    }

    #[test]
    fn prepare_path_accepts_dir() {
        let d = tempfile::tempdir().unwrap();
        assert!(prepare_path(d.path().to_str().unwrap()).is_ok());
    }

    #[test]
    fn ssh_to_https_converts_github_ssh() {
        assert_eq!(
            ssh_to_https("git@github.com:owner/repo.git"),
            "https://github.com/owner/repo.git"
        );
        assert_eq!(
            ssh_to_https("git@github.com:owner/repo"),
            "https://github.com/owner/repo"
        );
    }

    #[test]
    fn ssh_to_https_leaves_https_unchanged() {
        let url = "https://github.com/owner/repo.git";
        assert_eq!(ssh_to_https(url), url);
    }

    #[test]
    fn ssh_to_https_leaves_non_github_unchanged() {
        let url = "git@gitlab.com:owner/repo.git";
        assert_eq!(ssh_to_https(url), url);
    }

    fn git_out(dir: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(o.status.success(), "git {args:?}");
        String::from_utf8_lossy(&o.stdout).into_owned()
    }

    // #1414: Atlas's own crew worktrees had no lock, so anybody's `git worktree remove --force` took them.
    #[tokio::test]
    async fn crew_worktrees_are_locked_and_atlas_releases_them_also_after_a_crash() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let base = tmp.path().join("hostd");
        let p = ProjectRef::Git {
            url,
            branch: Some("main".into()),
        };
        let git = Git::local();
        let w = prepare(&p, "crewmate-a", &base, None, &git).await.unwrap();
        let tree = tasks_dir(&base, "crewmate-a", None).join("t1");
        std::fs::create_dir_all(tree.parent().unwrap()).unwrap();
        let own = task_branch("crewmate-a", "t1");
        let start = TaskStart {
            crewmate_id: "crewmate-a",
            task_id: "t1",
            previous: None,
            branch: Some("main"),
            pr_branch: None,
            resume: false,
            task_branch: Some(&own),
        };
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        let locks = || {
            let mut found: Vec<String> = git_out(&w, &["worktree", "list", "--porcelain"])
                .lines()
                .filter_map(|l| l.strip_prefix("locked ").map(str::to_string))
                .collect();
            found.sort();
            found
        };
        assert_eq!(
            locks(),
            ["owner=app:atlas crewmate-a", "owner=app:atlas t1"]
        );

        // A directory lost with its lock still recorded is made again, for the task and for the crewmate.
        std::fs::remove_dir_all(&tree).unwrap();
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .expect("the task's worktree again");
        remove_task_tree(&w, &tree, "crewmate-a", "t1", &git)
            .await
            .unwrap();
        assert!(!tree.exists());
        assert_eq!(locks(), ["owner=app:atlas crewmate-a"]);
        std::fs::remove_dir_all(&w).unwrap();
        prepare(&p, "crewmate-a", &base, None, &git)
            .await
            .expect("the crewmate's worktree again");

        // Deleting the crewmate releases what a task that never ended left locked.
        start_task_tree(&w, &tree, &git, None, &start)
            .await
            .unwrap();
        let shared = base.join("projects").join(git_slug(match &p {
            ProjectRef::Git { url, .. } => url,
            ProjectRef::Path { .. } => unreachable!(),
        }));
        let _ = remove_checkout(&base, "crewmate-a").await;
        let left = git_out(&shared, &["worktree", "list", "--porcelain"]);
        assert!(!left.contains("locked"), "{left}");
        assert!(!w.exists());
    }

    // Regression (#297): deleting a crewmate removed `crew/<id>/` with `remove_dir_all` only, so the
    // shared clone kept the worktree's metadata and the local branch `atlas/<id>/...` for good.
    #[tokio::test]
    async fn removing_a_checkout_leaves_no_worktree_or_branch_in_the_shared_clone() {
        let tmp = tempfile::tempdir().unwrap();
        let url = remote_repo(tmp.path());
        let base = tmp.path().join("hostd");
        let p = ProjectRef::Git {
            url,
            branch: Some("feat/x".into()),
        };
        let a = prepare(&p, "crewmate-a", &base, None, &Git::local())
            .await
            .unwrap();
        let b = prepare(&p, "crewmate-b", &base, None, &Git::local())
            .await
            .unwrap();
        // Uncommitted work in the worktree goes with the crewmate.
        std::fs::write(a.join("scratch.txt"), "wip").unwrap();
        let shared = std::fs::read_dir(base.join("projects"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(
            git_out(&shared, &["branch", "--list", "atlas/crewmate-a/*"])
                .contains("atlas/crewmate-a/feat/x")
        );

        remove_checkout(&base, "crewmate-a").await.unwrap();

        assert!(!a.exists(), "the worktree directory is gone");
        let worktrees = git_out(&shared, &["worktree", "list", "--porcelain"]);
        assert!(!worktrees.contains("crewmate-a"), "{worktrees}");
        assert!(
            git_out(&shared, &["branch", "--list", "atlas/crewmate-a/*"])
                .trim()
                .is_empty()
        );
        // The other crewmate is untouched, and a new worktree for the same id can be made again.
        assert!(worktrees.contains("crewmate-b") && b.join(".git").exists());
        assert!(
            git_out(&shared, &["branch", "--list", "atlas/crewmate-b/*"]).contains("crewmate-b")
        );
        prepare(&p, "crewmate-a", &base, None, &Git::local())
            .await
            .expect("same id again");
        // A crewmate with no checkout has nothing to remove.
        remove_checkout(&base, "never-had-one").await.unwrap();
    }

    // Regression (security review of #448, B2): the branch, the remote and the fetch ran git as the crew
    // user in the crewmate's own tree. All of them go through the helper now: a planted `core.fsmonitor`
    // only ever runs as the crewmate (the planted command records `$USER`).
    #[cfg(unix)]
    #[tokio::test]
    async fn the_branch_the_remote_and_the_fetch_never_run_a_crewmates_git_config_as_hostd() {
        use crate::crew::spawn::testing::{Rig, USER, rig};
        let rig = rig();
        let marker = rig.booby_trapped_repo();
        let hostd = tempfile::tempdir().unwrap();
        let store =
            crate::crew::store::CrewStore::new(hostd.path()).with_isolation(Some(rig.setup()));
        let work = rig.work();
        let git = store.git_in(&work);
        assert!(git.is_crewmate());
        assert!(current_branch(&work, &git).await.is_some());
        let _ = infer_github_repo(&work, &git).await;
        fetch(&work, &git, None).await.unwrap();
        let users = Rig::marker_users(&marker);
        assert!(!users.is_empty(), "no command triggered core.fsmonitor");
        assert!(users.iter().all(|u| u == USER), "{users:?}");
    }
}
