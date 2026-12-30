//! `atlas work done`: a worktree goes only with proof that nothing is lost, and the branch stays.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::clean;
use super::git::{default_base, git, run};
use super::journal;
use super::local;
use super::registry;
use super::repo::{Ctx, Refusal, Repo, Tree};
use super::save;

/// What makes a removal safe, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Proof {
    /// Clean, and HEAD is in a merged pull request's head.
    MergedPr,
    /// Clean, and HEAD is on the remote.
    Pushed,
    /// Clean, and merging it into the base would add nothing.
    OnBase,
    /// A `wt save` holds this very tree.
    Saved,
}

pub(super) struct Verdict {
    pub(super) proof: Proof,
    modified: Vec<String>,
    deleted: Vec<String>,
    /// Ignored paths that go to the journal, so they stay on the disk.
    pub(super) kept: Vec<String>,
}

/// The pull request of `branch`: `(state, head)`; `None` when `gh` cannot say.
async fn pull_request(ctx: &Ctx, branch: &str) -> Option<(String, String)> {
    let args = ["pr", "view", branch, "--json", "state,headRefOid"];
    let o = (ctx.gh)(args.map(str::to_string).to_vec()).await.ok()?;
    let v: serde_json::Value = serde_json::from_str(&o.stdout)
        .ok()
        .filter(|_| o.code == Some(0))?;
    Some((
        v["state"].as_str()?.to_string(),
        v["headRefOid"].as_str()?.to_string(),
    ))
}

async fn succeeds(dir: &Path, args: &[&str]) -> bool {
    git(dir, args).await.is_ok()
}

/// What GitHub says of every branch, asked once for a whole `gc`.
#[derive(Default)]
pub(super) struct Hub {
    /// The newest open, else merged, pull request of a branch: `(state, head)`.
    pulls: HashMap<String, (String, String)>,
    /// Worktree heads a merged pull request contains.
    landed: HashSet<String>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listed {
    head_ref_name: String,
    head_ref_oid: String,
    base_ref_name: String,
}

/// `None` when `gh` cannot say: an answer that is missing only takes a proof away.
async fn listed(ctx: &Ctx, state: &str) -> Option<Vec<Listed>> {
    let fields = "headRefName,headRefOid,baseRefName";
    let args = [
        "pr", "list", "--state", state, "--limit", "200", "--json", fields,
    ];
    let o = (ctx.gh)(args.map(str::to_string).to_vec()).await.ok()?;
    serde_json::from_str(&o.stdout)
        .ok()
        .filter(|_| o.code == Some(0))
}

/// Of `heads`, those with commits the base lacks that a pull request merged into it contains: a batch, or a squash
/// under another name. A head already on the base proves nothing by being in one (a new worktree is).
async fn batched(repo: &Repo, merged: &[Listed], heads: &[&str]) -> HashSet<String> {
    let base = default_base(&repo.root).await;
    let into = base.trim_start_matches("origin/");
    let merged: Vec<&str> = merged
        .iter()
        .filter(|p| p.base_ref_name == into)
        .map(|p| p.head_ref_oid.as_str())
        .collect();
    let mut own = Vec::new();
    for head in heads {
        if !succeeds(&repo.root, &["merge-base", "--is-ancestor", head, &base]).await {
            own.push(*head);
        }
    }
    crate::merged::landed(&repo.root, &own, &merged)
        .await
        .unwrap_or_default()
}

impl Hub {
    pub(super) async fn read(ctx: &Ctx, repo: &Repo) -> Self {
        let (open, merged) = tokio::join!(listed(ctx, "open"), listed(ctx, "merged"));
        let merged = merged.unwrap_or_default();
        let heads: Vec<&str> = repo.trees.iter().map(|t| t.head.as_str()).collect();
        let landed = batched(repo, &merged, &heads).await;
        let mut pulls = HashMap::new();
        let open = open.unwrap_or_default();
        let all = open
            .iter()
            .map(|p| ("OPEN", p))
            .chain(merged.iter().map(|p| ("MERGED", p)));
        for (state, p) in all {
            pulls
                .entry(p.head_ref_name.clone())
                .or_insert_with(|| (state.to_string(), p.head_ref_oid.clone()));
        }
        Self { pulls, landed }
    }
}

/// The working directory of every other process.
pub(super) type Cwds = Result<Vec<(u32, PathBuf)>, String>;

pub(super) fn working_dirs() -> Cwds {
    // Windows cannot read another process's directory, and itself refuses to delete one that is in use.
    if cfg!(windows) {
        return Ok(Vec::new());
    }
    let table = atlas_core::procs::table();
    if table.is_empty() {
        return Err("the process list cannot be read".into());
    }
    Ok(table
        .iter()
        .filter(|p| p.pid != std::process::id())
        .filter_map(|p| Some((p.pid, atlas_core::procs::cwd(p.pid)?)))
        .collect())
}

/// The processes whose working directory is inside `dir`.
pub(super) fn processes_inside(dir: &Path, cwds: &Cwds) -> Result<Vec<u32>, String> {
    let dir = atlas_core::paths::canonical(dir).unwrap_or_else(|_| dir.to_path_buf());
    Ok(cwds
        .as_ref()
        .map_err(String::clone)?
        .iter()
        .filter(|(_, cwd)| cwd.starts_with(&dir))
        .map(|(pid, _)| *pid)
        .collect())
}

#[derive(Default)]
struct Changes {
    modified: Vec<String>,
    deleted: Vec<String>,
    untracked: Vec<String>,
    /// Secrets git does not have.
    envs: Vec<String>,
}

/// What differs from HEAD; a state a removal cannot keep is refused here.
async fn changes(t: &Tree) -> Result<Changes, Refusal> {
    let path = t.path.display();
    let status = git(
        &t.path,
        &[
            "--no-optional-locks",
            "status",
            "--porcelain=v2",
            "-z",
            "--no-renames",
            "--untracked-files=all",
        ],
    )
    .await?;
    let mut c = Changes::default();
    for line in status.split('\0').filter(|l| !l.is_empty()) {
        if let Some(path) = line.strip_prefix("? ") {
            if super::ignored::is_secret(path) {
                c.envs.push(path.to_string());
            }
            c.untracked.push(path.trim_end_matches('/').to_string());
            continue;
        }
        // "1 XY sub mH mI mW hH hI path"
        let fields: Vec<&str> = line.splitn(9, ' ').collect();
        let [kind, xy, sub, .., file] = fields[..] else {
            return Err(Refusal::new(
                "wt.unknown_state",
                format!("git status of {path} is not understood: {line}"),
                None,
            ));
        };
        if kind != "1" {
            let message = format!("{path} has unmerged files");
            return Err(Refusal::new("wt.conflict", message, None));
        }
        if sub.starts_with('S') && sub.get(2..).is_some_and(|s| s != "..") {
            let message = format!("a submodule of {path} has work of its own: {file}");
            return Err(Refusal::new("wt.submodule", message, None));
        }
        let (x, y) = xy.split_at(1);
        if x == "A" && super::ignored::is_secret(file) {
            c.envs.push(file.to_string());
        }
        if x != "." && y != "." {
            let message = format!("{file} is staged with a content that is not the file's");
            return Err(Refusal::new("wt.staged", message, None));
        }
        if x == "D" || y == "D" {
            c.deleted.push(file.to_string());
        } else {
            c.modified.push(file.to_string());
        }
    }
    Ok(c)
}

/// Somebody else's, or in use: who is there is asked before anything git says of it.
fn in_use(ctx: &Ctx, repo: &Repo, t: &Tree, cwds: &Cwds) -> Result<(), Refusal> {
    let path = t.path.display();
    let refuse =
        |code, message: String, next: Option<String>| Err(Refusal::new(code, message, next));
    if t.main {
        return refuse("wt.primary", "it is the primary checkout".into(), None);
    }
    if let Some(lock) = &t.lock
        && !ctx.caller.may_unlock(lock)
    {
        return refuse(
            "wt.locked",
            format!("{path} is locked: \"{lock}\"; only its owner removes it"),
            None,
        );
    }
    if let Some(nested) = repo
        .trees
        .iter()
        .find(|o| o.path != t.path && o.path.starts_with(&t.path))
    {
        return refuse(
            "wt.nested",
            format!("another worktree is inside it: {}", nested.path.display()),
            Some(format!("atlas work done {}", nested.name())),
        );
    }
    let inside = processes_inside(&t.path, cwds).map_err(|e| {
        Refusal::new(
            "wt.process",
            format!("cannot tell whether a process is inside {path}: {e}"),
            None,
        )
    })?;
    if !inside.is_empty() {
        let pids: Vec<String> = inside.iter().map(u32::to_string).collect();
        return refuse(
            "wt.process",
            format!("processes are inside {path}: pid {}", pids.join(", ")),
            None,
        );
    }
    Ok(())
}

/// Every reason to keep `t`, or what proves it can go. Changes nothing.
pub(super) async fn judge(
    ctx: &Ctx,
    repo: &Repo,
    t: &Tree,
    hub: Option<&Hub>,
    cwds: &Cwds,
) -> Result<Verdict, Refusal> {
    in_use(ctx, repo, t, cwds)?;
    let (path, name) = (t.path.display(), t.name());
    let refuse =
        |code, message: String, next: Option<String>| Err(Refusal::new(code, message, next));
    let pr = match (&t.branch, hub) {
        (Some(b), Some(hub)) => hub.pulls.get(b).cloned(),
        (Some(b), None) => pull_request(ctx, b).await,
        (None, _) => None,
    };
    if pr.as_ref().is_some_and(|(state, _)| state == "OPEN") {
        return refuse(
            "wt.pr_open",
            format!("the pull request of {name} is open"),
            Some("gh pr view --web".into()),
        );
    }

    let Changes {
        mut modified,
        deleted,
        untracked,
        mut envs,
    } = changes(t).await?;
    let found = super::ignored::ignored(Some(&repo.root), &t.path).await?;
    envs.extend(found.envs);
    if !envs.is_empty() {
        return refuse(
            "wt.env",
            format!(
                "secrets that exist only there, move or delete them yourself: {}",
                envs.join(", ")
            ),
            None,
        );
    }
    let dirty = !(modified.is_empty() && deleted.is_empty() && untracked.is_empty());
    modified.extend(untracked.iter().cloned());
    let merged = pr.as_ref().is_some_and(|(state, _)| state == "MERGED");
    let batch = match hub {
        Some(hub) => hub.landed.contains(&t.head),
        // Asked only when the branch's own pull request cannot prove it.
        None if !dirty && !merged => {
            let merged = listed(ctx, "merged").await.unwrap_or_default();
            batched(repo, &merged, &[&t.head]).await.contains(&t.head)
        }
        None => false,
    };
    if let Some(proof) = proof(repo, t, pr, batch, dirty).await? {
        return Ok(Verdict {
            proof,
            modified,
            deleted,
            kept: found.keep,
        });
    }
    let save_it = Some(format!("atlas work save {name}"));
    let (code, message) = if !untracked.is_empty() {
        let n = untracked.len();
        ("wt.untracked", format!("{n} untracked file(s) in {path}"))
    } else if dirty {
        ("wt.dirty", format!("uncommitted changes in {path}"))
    } else {
        (
            "wt.unpushed",
            format!("{name} has commits that are on no remote"),
        )
    };
    Err(Refusal::new(code, message, save_it))
}

/// The strongest proof that the work of `t` is elsewhere, `None` when there is none.
async fn proof(
    repo: &Repo,
    t: &Tree,
    pr: Option<(String, String)>,
    batch: bool,
    dirty: bool,
) -> Result<Option<Proof>, Refusal> {
    let head = git(&t.path, &["rev-parse", "HEAD"])
        .await?
        .trim()
        .to_string();
    let unpushed = git(
        &t.path,
        &["rev-list", "--count", "HEAD", "--not", "--remotes"],
    )
    .await?
    .trim()
        != "0";
    if !dirty {
        if batch {
            return Ok(Some(Proof::MergedPr));
        }
        if let Some((state, sha)) = &pr
            && state == "MERGED"
            && succeeds(&t.path, &["merge-base", "--is-ancestor", &head, sha]).await
        {
            return Ok(Some(Proof::MergedPr));
        }
        if !unpushed {
            return Ok(Some(Proof::Pushed));
        }
        let base = default_base(&repo.root).await;
        let tree = git(&repo.root, &["rev-parse", &format!("{base}^{{tree}}")]).await?;
        if git(
            &repo.root,
            &["merge-tree", "--write-tree", "--no-messages", &base, &head],
        )
        .await
        .is_ok_and(|merged| merged.trim() == tree.trim())
        {
            return Ok(Some(Proof::OnBase));
        }
    }
    for r in save::saved_refs(t).await {
        let shot = save::snapshot(&t.path).await?;
        let kept = git(&t.path, &["rev-parse", &format!("{r}^{{tree}}")]).await?;
        // A nested repository is only a commit id in a tree: its files are not in the save.
        let nested = git(
            &t.path,
            &["diff-tree", "-r", "--no-renames", "HEAD", &shot.tree],
        )
        .await?
        .lines()
        .any(|l| l.split(' ').nth(1) == Some("160000") && l.starts_with(":000000"));
        if kept.trim() == shot.tree
            && !nested
            && succeeds(&t.path, &["merge-base", "--is-ancestor", &head, &r]).await
        {
            return Ok(Some(Proof::Saved));
        }
    }
    Ok(None)
}

#[derive(Debug, Serialize)]
pub struct Done {
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub proof: Proof,
    /// `false` only with `--dry-run`.
    pub removed: bool,
}

pub async fn done(ctx: &Ctx, repo: &Repo, name: &str, dry_run: bool) -> Result<Done, Refusal> {
    let t = repo.get(name)?;
    // What is merged or gone on the remote decides the proof; offline, the last fetch is what is known.
    if !dry_run {
        let _ = git(&repo.root, &["fetch", "-q", "--prune", "origin"]).await;
    }
    if !t.path.is_dir() {
        return Err(Refusal::new(
            "wt.gone",
            format!(
                "{} is not there any more; git still records it",
                t.path.display()
            ),
            Some(format!(
                "atlas work restore {}",
                t.branch.clone().unwrap_or_else(|| t.name())
            )),
        ));
    }
    if !dry_run {
        journal::recover(&ctx.base, &repo.root, &t.path).await?;
    }
    let verdict = judge(ctx, repo, t, None, &working_dirs()).await?;
    let out = Done {
        name: t.name(),
        path: t.path.to_string_lossy().into_owned(),
        branch: t.branch.clone(),
        proof: verdict.proof,
        removed: !dry_run,
    };
    if !dry_run {
        remove(ctx, repo, t, verdict).await?;
        journal::expire(&ctx.base, &repo.root);
    }
    Ok(out)
}

pub(super) async fn remove(
    ctx: &Ctx,
    repo: &Repo,
    t: &Tree,
    mut v: Verdict,
) -> Result<(), Refusal> {
    let wt: &Path = &t.path;
    let wt_s = wt.to_string_lossy().into_owned();
    let port = registry::load_at(&registry::path_in(&ctx.base))?
        .iter()
        .find(|e| {
            atlas_core::worktree_lock::norm(&e.root) == atlas_core::worktree_lock::norm(&wt_s)
        })
        .map(|e| e.port_offset);
    if let Some(cmd) = local::worktree_config(&repo.root).await.archive {
        let argv = atlas_core::sys::shell_argv(&cmd);
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let env = local::hook_env(&repo.root, wt, &t.name(), port.unwrap_or_default());
        let head = git(wt, &["rev-parse", "HEAD"]).await?;
        let _ = run(wt, &refs, &env, local::ARCHIVE_TIMEOUT_MS).await;
        // What the hook wrote was not judged: it goes to the journal with the rest.
        if git(wt, &["rev-parse", "HEAD"]).await? != head {
            let message = format!("the archive hook moved HEAD of {wt_s}");
            return Err(Refusal::new(
                "wt.changed",
                message,
                Some(format!("atlas work done {}", t.name())),
            ));
        }
        let now = changes(t).await?;
        v.modified = now.modified;
        v.modified.extend(now.untracked);
        v.deleted = now.deleted;
    }
    let mut files = super::ignored::ignored(Some(&repo.root), wt).await?.keep;
    let dirty = !v.modified.is_empty() || !v.deleted.is_empty();
    files.extend(v.modified);
    let kept = journal::stash(&ctx.base, &repo.root, wt, files, v.deleted).await?;

    let result = async {
        if dirty {
            // What differed from HEAD is in the journal now; git's own removal (never forced) checks the rest.
            git(wt, &["reset", "-q"]).await?;
            git(wt, &["checkout", "-q", "--", "."]).await?;
        }
        if t.lock.is_some() {
            git(&repo.root, &["worktree", "unlock", &wt_s]).await?;
        }
        let dir: PathBuf = wt.to_path_buf();
        let in_wt = super::git::runner(dir);
        let in_root = super::git::runner(repo.root.clone());
        let removed: Result<(), String> = clean::remove(&in_wt, &in_root, &wt_s, false)
            .await
            .map_err(String::from);
        if removed.is_err()
            && let Some(reason) = &t.lock
        {
            let _ = git(&repo.root, &["worktree", "lock", "--reason", reason, &wt_s]).await;
        }
        removed
    }
    .await;
    if let Err(e) = result {
        kept.undo();
        return Err(e.into());
    }
    kept.commit()?;
    registry::edit_at(&registry::path_in(&ctx.base), |all| {
        all.retain(|x| {
            x.host.is_some()
                || atlas_core::worktree_lock::norm(&x.root)
                    != atlas_core::worktree_lock::norm(&wt_s)
        });
        Ok(())
    })?;
    Ok(())
}
