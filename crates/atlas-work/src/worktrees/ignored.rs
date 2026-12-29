//! What git does not track in a worktree: what a tool writes again, what is a secret, and what a removal must keep.

use std::path::Path;

use super::git::git;

/// Folders that are only ever output: a tool names them its own (`CACHEDIR.TAG` marks the others). A name like
/// `dist`, `build` or `.wrangler` (a local database lives there) proves nothing.
const REBUILT: [&str; 8] = [
    "target",
    ".target.atlas-seeding",
    "node_modules",
    ".svelte-kit",
    ".astro",
    ".turbo",
    "__pycache__",
    ".dart_tool",
];

fn rebuilt(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if path.is_dir() && !path.is_symlink() {
        return REBUILT.contains(&name) || path.join("CACHEDIR.TAG").is_file();
    }
    name == ".DS_Store"
        || name == ".metadata_never_index"
        || [".tsbuildinfo", ".pyc", ".g.dart", ".freezed.dart"]
            .iter()
            .any(|s| name.ends_with(s))
}

/// A file that is a secret by its name: `.env*` (the checked-in kind of example is not) and keys and credentials.
/// Only one git does not have yet is treated as such; a committed one is what the repository publishes.
pub(super) fn is_secret(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.ends_with(".pub") {
        return false;
    }
    if name.starts_with(".env") {
        return ![".example", ".sample", ".template", ".dist"]
            .iter()
            .any(|s| name.ends_with(s));
    }
    matches!(name, ".npmrc" | ".netrc" | ".pypirc")
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks"]
            .iter()
            .any(|s| name.ends_with(s))
        || ["id_rsa", "id_ed25519", "id_ecdsa"]
            .iter()
            .any(|p| name.starts_with(p))
        || (name.ends_with(".json")
            && (name.starts_with("credentials") || name.starts_with("service-account")))
}

/// The primary checkout has the same thing at `rel`: a link into it, or a file with the same bytes.
fn also_in(root: Option<&Path>, wt: &Path, rel: &str) -> bool {
    let Some(root) = root else {
        return false;
    };
    let (ours, theirs) = (wt.join(rel), root.join(rel));
    if ours.is_symlink() {
        return ours.canonicalize().is_ok_and(|t| t.starts_with(root));
    }
    ours.is_file()
        && matches!((std::fs::read(&ours), std::fs::read(&theirs)), (Ok(a), Ok(b)) if a == b)
}

/// The ignored things of a worktree that no command makes again.
pub(super) struct Ignored {
    /// Files and whole folders to move aside.
    pub(super) keep: Vec<String>,
    /// Secrets among them.
    pub(super) envs: Vec<String>,
}

/// `root`: the primary checkout, whose own copies are no loss; `None` lists those too.
pub(super) async fn ignored(root: Option<&Path>, wt: &Path) -> Result<Ignored, String> {
    let list = git(
        wt,
        &[
            "ls-files",
            "-z",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
        ],
    )
    .await?;
    // Off the runtime: walking the ignored folders is long, and `gc` judges many worktrees at once.
    let (root, wt) = (root.map(Path::to_path_buf), wt.to_path_buf());
    tokio::task::spawn_blocking(move || sort(root.as_deref(), &wt, &list))
        .await
        .map_err(|e| e.to_string())?
}

/// Of what git lists as ignored, what a removal has to keep.
fn sort(root: Option<&Path>, wt: &Path, list: &str) -> Result<Ignored, String> {
    let mut out = Ignored {
        keep: Vec::new(),
        envs: Vec::new(),
    };
    for rel in list.split('\0').filter(|p| !p.is_empty()) {
        let rel = rel.trim_end_matches('/');
        if rebuilt(&wt.join(rel)) || also_in(root, wt, rel) {
            continue;
        }
        envs_under(root, wt, rel, &mut out.envs)?;
        out.keep.push(rel.to_string());
    }
    Ok(out)
}

fn envs_under(
    root: Option<&Path>,
    wt: &Path,
    rel: &str,
    out: &mut Vec<String>,
) -> Result<(), String> {
    let path = wt.join(rel);
    if !path.is_dir() || path.is_symlink() {
        if is_secret(rel) && !also_in(root, wt, rel) {
            out.push(rel.to_string());
        }
        return Ok(());
    }
    let dir = std::fs::read_dir(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    for entry in dir {
        let entry = entry.map_err(|e| format!("{}: {e}", path.display()))?;
        let child = format!("{rel}/{}", entry.file_name().to_string_lossy());
        if !(entry.path().is_dir() && rebuilt(&entry.path())) {
            envs_under(root, wt, &child, out)?;
        }
    }
    Ok(())
}
