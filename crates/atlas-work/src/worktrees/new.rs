//! `atlas work new`: hostd's [`local::create`](super::local::create) for the caller of a command, idempotent.

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use super::git::{git, ref_exists};
use super::local::{self, CreateOpts, CreateReq};
use super::naming::slug;
use super::repo::{Ctx, Refusal, Repo, Tree, register};

#[derive(Debug, Default)]
pub struct New<'a> {
    pub name: &'a str,
    pub from: Option<&'a str>,
    pub dry_run: bool,
}

#[derive(Debug, Serialize)]
pub struct Made {
    pub name: String,
    pub path: String,
    pub branch: String,
    /// `false`: it was there already (or `--dry-run`).
    pub created: bool,
    pub port_offset: Option<u16>,
    pub locked_by: String,
    pub setup: Value,
    pub seed: Value,
    /// Seconds since `origin` was last fetched.
    pub base_age_secs: Option<u64>,
}

/// A name with a `/`, or one of an existing branch, is the branch; any other gets the user's prefix, as on the phone.
async fn branch_of(base: &Path, repo: &Repo, name: &str) -> Result<String, Refusal> {
    let exact = name.contains('/')
        || ref_exists(&repo.root, &format!("refs/heads/{name}")).await
        || ref_exists(&repo.root, &format!("refs/remotes/origin/{name}")).await;
    let branch = if exact {
        name.to_string()
    } else {
        let slugged = slug(name);
        match local::branch_prefix(&local::settings(base), &repo.root).await {
            Some(p) => format!("{p}/{slugged}"),
            None => slugged,
        }
    };
    git(&repo.root, &["check-ref-format", "--branch", &branch])
        .await
        .map_err(|_| {
            Refusal::new(
                "wt.bad_name",
                format!("{name:?} is not a branch name"),
                None,
            )
        })?;
    Ok(branch)
}

pub async fn new(ctx: &Ctx, repo: &Repo, req: New<'_>) -> Result<Made, Refusal> {
    if slug(req.name).is_empty() {
        return Err(Refusal::new(
            "wt.bad_name",
            format!("{:?} is not a name", req.name),
            None,
        ));
    }
    let branch = branch_of(&ctx.base, repo, req.name).await?;
    let lock = ctx.caller.lock_reason(&slug(req.name))?;
    let there: Option<&Tree> = repo
        .trees
        .iter()
        .find(|t| t.branch.as_deref() == Some(branch.as_str()) && t.path.is_dir());
    let mut made = Made {
        name: String::new(),
        path: String::new(),
        branch: branch.clone(),
        created: false,
        port_offset: None,
        locked_by: lock.clone(),
        setup: Value::Null,
        seed: Value::Null,
        base_age_secs: None,
    };

    if let Some(t) = there {
        resume(ctx, repo, t, &mut made, req.dry_run).await?;
        return Ok(made);
    }

    if req.from.is_some() && ref_exists(&repo.root, &format!("refs/heads/{branch}")).await {
        return Err(Refusal::new(
            "wt.branch_exists",
            format!("{branch} exists already; --from only starts a new branch"),
            Some(format!("atlas work new {}", req.name)),
        ));
    }
    if req.dry_run {
        let s = local::settings(&ctx.base);
        made.name = slug(req.name);
        made.path = local::parent_for(&s, &repo.root)
            .join(&made.name)
            .to_string_lossy()
            .into_owned();
        return Ok(made);
    }
    let entry = register(&ctx.base, &repo.root)?;
    // A record git still has of a deleted folder would refuse the branch.
    for gone in repo
        .trees
        .iter()
        .filter(|t| t.branch.as_deref() == Some(branch.as_str()))
    {
        if gone
            .lock
            .as_deref()
            .is_some_and(|l| ctx.caller.may_unlock(l))
        {
            let _ = git(
                &repo.root,
                &["worktree", "unlock", &gone.path.to_string_lossy()],
            )
            .await;
        }
        let _ = git(&repo.root, &["worktree", "prune"]).await;
    }
    let v = local::create_with(
        &ctx.base,
        &entry.id,
        CreateReq {
            name: Some(req.name.to_string()),
            base: req.from.map(str::to_string),
        },
        CreateOpts {
            branch: Some(branch),
            lock: Some(lock),
            no_setup: false,
        },
    )
    .await?;
    let w = &v["worktree"];
    let text = |k: &str| w[k].as_str().unwrap_or_default().to_string();
    made.name = text("name");
    made.path = text("path");
    made.created = true;
    made.port_offset = w["portOffset"].as_u64().map(|o| o as u16);
    made.setup = v["setup"].clone();
    made.seed = v["seed"].clone();
    made.base_age_secs = super::git::fetch_age(&repo.root).await;
    Ok(made)
}

/// The branch has a worktree: answer with it, and finish it when a run before did not.
async fn resume(
    ctx: &Ctx,
    repo: &Repo,
    t: &Tree,
    made: &mut Made,
    dry_run: bool,
) -> Result<(), Refusal> {
    let branch = made.branch.clone();
    if t.main {
        return Err(Refusal::new(
            "wt.in_primary",
            format!(
                "{branch} is checked out in the primary checkout {}",
                t.path.display()
            ),
            None,
        ));
    }
    if let Some(held) = &t.lock
        && !ctx.caller.may_unlock(held)
    {
        return Err(Refusal::new(
            "wt.locked",
            format!("{branch} is in {}, held by \"{held}\"", t.path.display()),
            None,
        ));
    }
    made.name = t.name();
    made.path = t.path.to_string_lossy().into_owned();
    made.locked_by = t.lock.clone().unwrap_or_default();
    if dry_run {
        return Ok(());
    }
    let git_dir = git(&t.path, &["rev-parse", "--absolute-git-dir"]).await?;
    // One that is already ready is only answered: no setup runs twice.
    if !Path::new(git_dir.trim()).join(local::READY).exists() {
        let entry = register(&ctx.base, &repo.root)?;
        let done = local::prepare(&ctx.base, &entry, &t.path, &branch, &made.name, true).await?;
        made.setup = done.setup;
        made.seed = serde_json::json!(done.seed);
        made.port_offset = Some(done.entry.port_offset);
    }
    Ok(())
}
