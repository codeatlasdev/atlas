//! The two files of people of a crew server, and the one lock over both.
//!
//! - `members.json`: the owner and the people who see the whole server, as it always was.
//! - `project-members.json`: the people who are on the server for some of its projects only ([`Member::projects`]). It is
//!   a file of its own so that going back is safe: a hostd from before it does not find the person of such a device and
//!   refuses it (`crew.member.unknown`). A new key in `members.json` would be dropped by it, and the person would see the
//!   whole server.
//!
//! An id that is in both (nothing here writes that) is the project person's: the narrower of the two.

use std::path::{Path, PathBuf};

use super::{DIR, Former, Member, OWNER, Role, handlers};
use crate::crew::store::GithubUser;
use crate::protocol::Failure;
use serde::{Deserialize, Serialize};

const WHOLE: &str = "members.json";
const PROJECTS: &str = "project-members.json";

#[derive(Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    members: Vec<Member>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    former: Vec<Former>,
}

/// One file of people: what it holds, in memory (this process is its only writer) and on disk.
pub(super) struct Book {
    path: PathBuf,
    pub(super) members: Vec<Member>,
    pub(super) former: Vec<Former>,
    /// Why the file could not be read: nothing is written over it until the owner has looked.
    fault: Option<String>,
}

impl Book {
    fn read(path: PathBuf) -> Self {
        let mut book = Self {
            path,
            members: vec![],
            former: vec![],
            fault: None,
        };
        // tree-access: hostd's own members file under its state dir, never a crewmate's tree
        let read = match std::fs::read_to_string(&book.path) {
            Ok(text) => serde_json::from_str::<File>(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return book,
            Err(e) => Err(e.to_string()),
        };
        match read {
            Ok(f) => {
                book.members = f.members;
                book.former = f.former;
            }
            Err(e) => {
                // i18n-ignore: log
                eprintln!("atlas crew: {} is unreadable: {e}", book.path.display());
                book.fault = Some(e);
            }
        }
        book
    }

    /// A file that cannot be read is never written over: every change is refused naming the file.
    fn writable(&self) -> Result<(), Failure> {
        if let Some(why) = &self.fault {
            return Err(format!(
                "{} cannot be read ({why}): fix or remove it before changing the members",
                self.path.display()
            )
            .into());
        }
        Ok(())
    }

    /// Write `members` and `former` and, only then, make them the copy in memory.
    fn commit(&mut self, members: Vec<Member>, former: Vec<Former>) -> Result<(), Failure> {
        let file = File { members, former };
        let text = serde_json::to_string_pretty(&file).map_err(|e| e.to_string())?;
        if let Some(dir) = self.path.parent() {
            // tree-access: hostd's own members directory under its state dir, never a crewmate's tree
            std::fs::create_dir_all(dir).map_err(|e| format!("members: {e}"))?;
        }
        crate::paths::write_private(&self.path, text.as_bytes())
            .map_err(|e| format!("members: {e}"))?;
        self.members = file.members;
        self.former = file.former;
        Ok(())
    }
}

/// Both files, under the one lock of [`super::Members`].
pub(super) struct Books {
    pub(super) whole: Book,
    pub(super) projects: Book,
}

impl Books {
    pub(super) fn read(hostd_dir: &Path) -> Self {
        let dir = hostd_dir.join(DIR);
        let mut projects = Book::read(dir.join(PROJECTS));
        // What this file says is never more than a person of some projects: a line without a project, or with the owner's
        // role in one, was not written here and is nobody.
        projects.members.retain_mut(|m| {
            m.projects.retain(|p| p.role < Role::Owner);
            m.role = highest(m);
            !m.projects.is_empty()
        });
        Self {
            whole: Book::read(dir.join(WHOLE)),
            projects,
        }
    }

    pub(super) fn find(&self, id: &str) -> Option<&Member> {
        let mut all = self.projects.members.iter().chain(&self.whole.members);
        all.find(|m| m.id == id)
    }

    /// The file that holds `id`.
    fn of(&mut self, id: &str) -> &mut Book {
        if self.projects.members.iter().any(|m| m.id == id) {
            &mut self.projects
        } else {
            &mut self.whole
        }
    }

    /// Put `m` on record, in the file of what they may see.
    pub(super) fn add(&mut self, m: Member) -> Result<(), Failure> {
        self.github_free(&m)?;
        let book = if m.projects.is_empty() {
            &mut self.whole
        } else {
            &mut self.projects
        };
        book.writable()?;
        let mut next = book.members.clone();
        next.push(m);
        book.commit(next, book.former.clone())
    }

    /// Change the record of `id` with `f` and keep it on disk, or change nothing: `(before, after)`.
    pub(super) fn change(
        &mut self,
        id: &str,
        f: impl FnOnce(&mut Member) -> Result<(), Failure>,
    ) -> Result<(Member, Member), Failure> {
        let book = self.of(id);
        book.writable()?;
        let mut next = book.members.clone();
        let at = match next.iter().position(|m| m.id == id) {
            Some(at) => at,
            // The owner is always a member; naming them or linking their GitHub account stores a record.
            None if id == OWNER => {
                next.push(Member::owner());
                next.len() - 1
            }
            None => return Err(handlers::not_found(id).into()),
        };
        let before = next[at].clone();
        f(&mut next[at])?;
        if !next[at].projects.is_empty() {
            next[at].role = highest(&next[at]);
        }
        let after = next[at].clone();
        if before.github != after.github {
            self.github_free(&after)?;
        }
        let book = self.of(id);
        book.commit(next, book.former.clone())?;
        Ok((before, after))
    }

    /// Take `id` off the records. With `at`, who they were is kept (`Former`), in one write: a name that outlives the
    /// member. Without it nothing was ever theirs (a join that failed half way).
    pub(super) fn remove(&mut self, id: &str, at: Option<u64>) -> Result<Member, Failure> {
        let book = self.of(id);
        book.writable()?;
        let mut next = book.members.clone();
        let i = next
            .iter()
            .position(|m| m.id == id)
            .ok_or_else(|| Failure::from(handlers::not_found(id)))?;
        let gone = next.remove(i);
        let mut former = book.former.clone();
        if let Some(removed_at) = at {
            former.retain(|f| f.id != gone.id);
            former.push(Former {
                id: gone.id.clone(),
                name: gone.name.clone(),
                role: gone.role,
                removed_at,
            });
        }
        book.commit(next, former)?;
        Ok(gone)
    }

    /// Two members never share a GitHub account: a pull request would credit it twice.
    fn github_free(&self, m: &Member) -> Result<(), Failure> {
        let Some(g) = &m.github else { return Ok(()) };
        let mut all = self.whole.members.iter().chain(&self.projects.members);
        if all.any(|o| o.id != m.id && o.github.as_ref().is_some_and(|o| o.id == g.id)) {
            return Err(taken(g));
        }
        Ok(())
    }
}

fn taken(g: &GithubUser) -> Failure {
    crate::protocol::invalid_argument(
        "github",
        "taken",
        format!("{} is already linked to another member", g.login),
    )
    .into()
}

/// The highest role a person of some projects has in any of them: what their devices may hold at most. What they may do
/// is decided per project (`reach`).
fn highest(m: &Member) -> Role {
    m.projects
        .iter()
        .map(|p| p.role)
        .max()
        .unwrap_or(Role::Viewer)
}
