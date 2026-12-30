//! The one way this crate runs a command: `git` in a folder, with the user's login environment.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;

use super::clean::{Fut, Out};

/// One command: its exit code (`None` = timed out) and output.
pub(super) async fn run(
    cwd: &Path,
    argv: &[&str],
    env: &BTreeMap<String, String>,
    timeout_ms: u64,
) -> Result<Out, String> {
    let argv: Vec<String> = argv.iter().map(|a| a.to_string()).collect();
    let v = atlas_core::exec::run(&cwd.to_string_lossy(), &argv, env, None, timeout_ms).await?;
    let text = |k: &str| {
        base64::engine::general_purpose::STANDARD
            .decode(v[k].as_str().unwrap_or_default())
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default()
    };
    Ok(Out {
        code: if v["timed_out"] == true {
            None
        } else {
            v["code"].as_i64()
        },
        stdout: text("stdout"),
        stderr: text("stderr"),
    })
}

/// `git -C dir args…`; non-zero exit → stderr as the error.
pub(super) async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let mut argv = vec!["git"];
    argv.extend(args);
    let o = run(dir, &argv, &BTreeMap::new(), 60_000).await?;
    if o.code == Some(0) {
        Ok(o.stdout)
    } else {
        Err(format!("git {}: {}", args.join(" "), o.stderr.trim()))
    }
}

pub(super) async fn ref_exists(dir: &Path, r: &str) -> bool {
    run(
        dir,
        &["git", "show-ref", "--verify", "--quiet", r],
        &BTreeMap::new(),
        15_000,
    )
    .await
    .is_ok_and(|o| o.code == Some(0))
}

/// `origin/<default>` when the remote has a HEAD, else `HEAD` (the desktop's `default_base`).
pub(super) async fn default_base(repo: &Path) -> String {
    match git(
        repo,
        &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
    )
    .await
    {
        Ok(s) if !s.trim().is_empty() => s.trim().to_string(),
        _ => "HEAD".to_string(),
    }
}

/// A `git` runner for [`clean::keep_reason`]: `git <args>` in `dir` on this machine.
pub(super) fn runner(dir: PathBuf) -> impl Fn(Vec<String>) -> Fut + Send + Sync {
    move |args| {
        let dir = dir.clone();
        Box::pin(async move {
            let mut argv = vec!["git".to_string()];
            argv.extend(args);
            let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
            run(&dir, &refs, &BTreeMap::new(), 60_000).await
        })
    }
}

/// Seconds since the primary checkout at `root` fetched; `None` when it never did, or the last try failed (git
/// leaves `FETCH_HEAD` empty then).
pub(super) async fn fetch_age(root: &Path) -> Option<u64> {
    let dir = git(
        root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await
    .ok()?;
    let meta = std::fs::metadata(Path::new(dir.trim()).join("FETCH_HEAD")).ok()?;
    let age = meta.modified().ok()?.elapsed().unwrap_or_default();
    (meta.len() > 0).then_some(age.as_secs())
}
