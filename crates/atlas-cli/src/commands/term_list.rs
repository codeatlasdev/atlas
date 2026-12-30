//! `atlas term ls` for a person, newest first: the name, the project and branch, who runs in it, its state and a
//! short id. `--json` is the list the host or the app answered, untouched. The short id is enough wherever `atlas
//! term` asks for one.

use std::path::Path;

use anyhow::{Result, bail};
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use serde_json::Value;

/// How much of an id is shown.
const SHORT: usize = 8;
/// A program's title can be a whole paragraph.
const NAME: usize = 40;

#[derive(Debug, Default)]
pub struct Row {
    pub pty: String,
    pub name: String,
    pub project: String,
    pub branch: String,
    /// The agent or program in it.
    pub who: String,
    /// `None` while it runs with nothing more to say.
    pub agent_state: Option<String>,
    pub exit_code: Option<i64>,
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn base_name(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map_or_else(|| path.to_owned(), |n| n.to_string_lossy().into_owned())
}

/// The project and branch of a folder, read from git's own files: no process per terminal.
fn place(cwd: &Path) -> (String, String) {
    let folder = |dir: &Path| base_name(&dir.to_string_lossy());
    for dir in cwd.ancestors() {
        let dot = dir.join(".git");
        let (project, git) = if dot.is_dir() {
            (folder(dir), dot)
        } else if let Ok(link) = std::fs::read_to_string(&dot) {
            // A linked worktree: `<repo>/.git/worktrees/<name>`.
            let Some(git) = link.trim().strip_prefix("gitdir: ") else {
                break;
            };
            let git = dir.join(git);
            let repo = git.ancestors().nth(3).map_or_else(|| folder(dir), folder);
            (repo, git)
        } else {
            continue;
        };
        let head = std::fs::read_to_string(git.join("HEAD")).unwrap_or_default();
        let branch = head.trim().strip_prefix("ref: refs/heads/").unwrap_or("");
        return (project, branch.to_owned());
    }
    (folder(cwd), String::new())
}

/// The rows of hostd's `pty_list`.
pub fn from_host(ptys: &Value) -> Vec<Row> {
    let mut list: Vec<&Value> = ptys.as_array().into_iter().flatten().collect();
    list.sort_by_key(|p| std::cmp::Reverse(p["created_at"].as_u64().unwrap_or(0)));
    list.into_iter()
        .map(|p| {
            let program = base_name(p["argv"][0].as_str().unwrap_or_default());
            let title = text(&p["title"]);
            let (project, branch) = place(Path::new(p["cwd"].as_str().unwrap_or_default()));
            Row {
                pty: text(&p["pty"]),
                name: if title.is_empty() {
                    program.clone()
                } else {
                    title
                },
                project,
                branch,
                // A crewmate's terminal is listed as the crewmate's, whatever title its agent set.
                who: match p["scope"]["pane_key"].as_str() {
                    Some(k) if k.starts_with("crew:") => {
                        format!("{program} [{}]", t!("cmd_hostd_term_crewmate"))
                    }
                    _ => program,
                },
                agent_state: None,
                exit_code: p["exited"]["code"].as_i64(),
            }
        })
        .collect()
}

/// The rows of the app's `terminal_list`, with its `worktree_list` for the project and branch. The app lists tabs in
/// the order they were opened.
pub fn from_app(terminals: &Value, worktrees: &Value) -> Vec<Row> {
    terminals
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .map(|x| {
            let worktree = worktrees
                .as_array()
                .into_iter()
                .flatten()
                .find(|w| w["id"] == x["worktree"]);
            let field = |key: &str| worktree.map(|w| text(&w[key])).unwrap_or_default();
            Row {
                pty: text(&x["pty"]),
                name: text(&x["label"]),
                project: field("repo"),
                branch: field("branch"),
                who: text(&x["agent"]),
                agent_state: x["state"].as_str().map(str::to_owned),
                exit_code: x["exited"]["code"].as_i64(),
            }
        })
        .collect()
}

fn state(row: &Row) -> (Mark, String) {
    if let Some(code) = row.exit_code {
        return (Mark::Off, t!("cmd_term_exited", code = code));
    }
    match row.agent_state.as_deref() {
        None => (Mark::Live, t!("cmd_term_running")),
        Some("idle") => (Mark::Off, t!("cmd_term_idle")),
        Some("working") => (Mark::Live, t!("cmd_term_working")),
        Some("waiting" | "blocked") => (Mark::Needs, t!("cmd_term_waiting")),
        Some(other) => (Mark::Live, other.to_owned()),
    }
}

pub fn render(out: Out, rows: &[Row]) -> String {
    if rows.is_empty() {
        return format!("  {}\n", out.dim(&t!("cmd_term_none")));
    }
    let cells: Vec<[String; 5]> = rows
        .iter()
        .map(|r| {
            let (mark, state) = state(r);
            let mut name: String = r.name.chars().take(NAME).collect();
            if name.len() < r.name.len() {
                name.push('…');
            }
            let place = [r.project.as_str(), r.branch.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            // The id is what a person types next: before the place, which is what a narrow line cuts.
            [
                format!("{} {}", out.mark(mark), out.strong(&name)),
                out.dim(&r.pty.chars().take(SHORT).collect::<String>()),
                state,
                out.dim(&r.who),
                place,
            ]
        })
        .collect();
    let mut s = String::new();
    for line in out.columns(2, &cells) {
        s.push_str(&line);
        s.push('\n');
    }
    s
}

/// The whole id of what was typed: an id as it is, or the only one that starts with it.
pub fn full_id(typed: &str, ids: &[&str]) -> Result<String> {
    if ids.contains(&typed) {
        return Ok(typed.to_owned());
    }
    let mut starting = ids.iter().filter(|id| id.starts_with(typed));
    match (starting.next(), starting.next()) {
        (Some(one), None) => Ok((*one).to_owned()),
        (Some(_), Some(_)) => bail!("{}", t!("cmd_term_ambiguous", id = typed)),
        // Not in the list (a tab id, or nothing): the host says what it is.
        (None, _) => Ok(typed.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_newest_comes_first_with_its_project_branch_and_a_short_id() {
        let repo = tempfile::tempdir().unwrap();
        let root = repo.path().join("shop");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/HEAD"), "ref: refs/heads/fix/cart\n").unwrap();
        let ptys = json!([
            { "pty": "11111111-old", "created_at": 1, "argv": ["/bin/zsh"], "cwd": root, "title": "",
              "exited": { "code": 1 } },
            { "pty": "22222222-new", "created_at": 2, "argv": ["omp"], "cwd": root, "title": "Cart bug",
              "exited": null },
        ]);
        let text = render(Out::plain(), &from_host(&ptys));
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].contains("Cart bug") && lines[0].contains("shop · fix/cart"));
        assert!(lines[0].contains("22222222"), "{text}");
        assert!(lines[1].contains("zsh") && lines[1].contains('1'), "{text}");
    }

    #[test]
    fn a_short_id_reaches_its_terminal_and_one_that_fits_two_is_refused() {
        let ids = ["abc-1", "abd-2"];
        assert_eq!(full_id("abd", &ids).unwrap(), "abd-2");
        assert!(full_id("ab", &ids).is_err());
        assert_eq!(full_id("tab-id", &ids).unwrap(), "tab-id");
    }
}
