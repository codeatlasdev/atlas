//! The git-level backstop: whatever tool runs `git push`, git calls the pre-push hook with one line per ref on stdin
//! (`<local ref> <local sha> <remote ref> <remote sha>`, githooks(5)). Same levels and overrides as the tool guard.

use super::{Action, Ctx, OVERRIDE_ENV, Refusal, Verdict};

pub struct PushRef<'a> {
    pub local_sha: &'a str,
    pub remote_ref: &'a str,
    pub remote_sha: &'a str,
}

pub fn parse_push_lines(stdin: &str) -> Vec<PushRef<'_>> {
    stdin
        .lines()
        .filter_map(|line| {
            let mut f = line.split_whitespace();
            let (_, local_sha, remote_ref, remote_sha) =
                (f.next()?, f.next()?, f.next()?, f.next()?);
            f.next().is_none().then_some(PushRef {
                local_sha,
                remote_ref,
                remote_sha,
            })
        })
        .collect()
}

fn zero(sha: &str) -> bool {
    !sha.is_empty() && sha.bytes().all(|c| c == b'0')
}

/// `is_ancestor(a, b)`: commit `a` is reachable from `b`.
pub fn decide_push(
    refs: &[PushRef<'_>],
    ctx: &Ctx,
    is_ancestor: &dyn Fn(&str, &str) -> bool,
) -> Verdict {
    let strict = ctx.strict(&ctx.cwd);
    let refuse = |action: Action, message: String| {
        (!ctx.lifted(action)).then(|| Refusal {
            action,
            message: format!(
                "{message}\nMaintainer override (the maintainer sets it for the one command): {OVERRIDE_ENV}={} git push …",
                action.name()
            ),
        })
    };
    for r in refs {
        let branch = r.remote_ref.strip_prefix("refs/heads/");
        let tag = r.remote_ref.strip_prefix("refs/tags/");
        let moved = !zero(r.remote_sha) && r.remote_sha != r.local_sha;
        let protected =
            branch.filter(|b| *b == "main" || *b == "master" || b.starts_with("release/"));
        let v = if let Some(branch) = protected.filter(|_| strict) {
            refuse(
                Action::Push,
                format!(
                    "refused: push to {branch}. main and release/* change only through a reviewed pull request: push a branch (git push -u origin <type/short-desc>) and open a draft PR (gh pr create --draft)."
                ),
            )
        } else if zero(r.local_sha) {
            refuse(
                Action::Delete,
                format!(
                    "refused: deleting {} on the remote is a maintainer action.",
                    r.remote_ref
                ),
            )
        } else if let Some(tag) = tag.filter(|_| moved) {
            refuse(
                Action::Delete,
                format!("refused: moving the tag {tag}; v* tags are immutable, create a new tag."),
            )
        } else if let Some(branch) =
            branch.filter(|_| moved && !is_ancestor(r.remote_sha, r.local_sha))
        {
            refuse(
                Action::ForcePush,
                format!(
                    "refused: {branch} on the remote has commits your push would drop (this is a force-push, or your clone is behind: git fetch and rebase first). Do not rewrite remote history."
                ),
            )
        } else {
            None
        };
        if v.is_some() {
            return v;
        }
    }
    None
}
