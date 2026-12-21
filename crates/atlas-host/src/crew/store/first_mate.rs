//! The first mate (#1259): the crewmate that takes what names no crewmate (Telegram plain text and photos, the phone's
//! quick send, the desktop's "New task"). One per crew group and one for the crewmates in no group, kept in `crew.json`
//! (`first_mates`: scope → crewmate id; the scope of the crewmates in no group is `""`, a group's is its id).
//!
//! The mark is kept only while it is true: the crewmate exists, is in that scope's group and is not archived. Archiving,
//! deleting or moving it out of the group takes the mark off ([`CrewStore::clear_first_mate_of`]); archiving also keeps its
//! name (`first_mate_archived`) until the bot has told the owner, so the next unaddressed message says why it asks.

use std::io;

use super::{CrewStore, Crewmate, Status};

/// The scope of the crewmates that are in no group.
const DEFAULT_SCOPE: &str = "";

/// One writer at a time: a read of `crew.json`, a change to the marks and the write are one step.
static CHANGES: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

fn scope_of(group: Option<&str>) -> &str {
    group.unwrap_or(DEFAULT_SCOPE)
}

/// Who takes a message that names no crewmate.
#[derive(Debug, Clone)]
pub enum FirstMate {
    /// This crewmate: the one marked, or the only one there is to take it.
    Is(Box<Crewmate>),
    /// Nobody is marked and there is more than one to choose from: `choices` (by name), and the name of the first mate that
    /// was archived since the owner was last told, if one was.
    Ask {
        choices: Vec<Crewmate>,
        archived: Option<String>,
    },
    /// There is nobody to take it.
    Nobody,
}

impl CrewStore {
    /// The active crewmates a message with no name could go to in `group` (`None`: the whole server), by name.
    fn first_mate_choices(&self, group: Option<&str>) -> Vec<Crewmate> {
        let mut all: Vec<Crewmate> = self
            .list_crewmates()
            .into_iter()
            .filter(|c| self.crewmate_status(&c.id) != Status::Archived)
            .filter(|c| group.is_none_or(|g| self.group_of(&c.id).as_deref() == Some(g)))
            .collect();
        all.sort_by_cached_key(|c| (c.name.to_lowercase(), c.id.clone()));
        all
    }

    /// The marked crewmate of a scope when the mark is still true.
    fn marked(&self, group: Option<&str>) -> Option<Crewmate> {
        let id = self
            .load_crew_settings()
            .first_mates
            .get(scope_of(group))?
            .clone();
        let c = self.load_crewmate(&id).ok()?;
        (self.crewmate_status(&id) != Status::Archived && self.group_of(&id).as_deref() == group)
            .then_some(c)
    }

    /// The first mate of `group` (`None`: the crewmates in no group), a true mark only.
    pub fn first_mate_of(&self, group: Option<&str>) -> Option<Crewmate> {
        self.marked(group)
    }

    /// Whether `crewmate_id` is the first mate of the scope it is in.
    pub fn is_first_mate(&self, crewmate_id: &str) -> bool {
        self.marked(self.group_of(crewmate_id).as_deref())
            .is_some_and(|c| c.id == crewmate_id)
    }

    /// Who takes a message that names no crewmate sent for `group` (`None`: from no group, the whole server). The mark of
    /// that scope; with no mark, the only crewmate there is; with several, the owner chooses.
    pub fn resolve_first_mate(&self, group: Option<&str>) -> FirstMate {
        if let Some(c) = self.marked(group) {
            return FirstMate::Is(Box::new(c));
        }
        let mut choices = self.first_mate_choices(group);
        match choices.len() {
            0 => FirstMate::Nobody,
            1 => FirstMate::Is(Box::new(choices.remove(0))),
            _ => FirstMate::Ask {
                choices,
                archived: {
                    let notes = self.load_crew_settings().first_mate_archived;
                    // Asked for the whole server: one archived anywhere is worth saying.
                    match group {
                        Some(g) => notes.get(g).cloned(),
                        None => notes
                            .get(DEFAULT_SCOPE)
                            .or_else(|| notes.values().next())
                            .cloned(),
                    }
                },
            },
        }
    }

    /// Make `crewmate_id` the first mate of the group it is in, or with `None` take the mark off `group`. Returns the
    /// crewmates whose `first_mate` changed (the one before and the one now), for the push.
    pub fn set_first_mate(
        &self,
        crewmate_id: Option<&str>,
        group: Option<&str>,
    ) -> io::Result<Vec<String>> {
        let _changes = CHANGES.lock();
        let mut settings = self.load_crew_settings();
        let scope = match crewmate_id {
            Some(id) => scope_of(self.group_of(id).as_deref()).to_string(),
            None => scope_of(group).to_string(),
        };
        let mut changed: Vec<String> = settings
            .first_mates
            .get(&scope)
            .cloned()
            .into_iter()
            .collect();
        match crewmate_id {
            Some(id) => {
                settings.first_mates.insert(scope.clone(), id.to_string());
                changed.push(id.to_string());
            }
            None => {
                settings.first_mates.remove(&scope);
            }
        }
        settings.first_mate_archived.remove(&scope);
        self.save_crew_settings(&settings)?;
        changed.sort();
        changed.dedup();
        Ok(changed)
    }

    /// Take every mark off `crewmate_id` (it was archived, deleted or moved to another group). `archived`: it is archived, so
    /// its name is kept for the bot to say why the next message asks.
    pub fn clear_first_mate_of(&self, crewmate_id: &str, archived: Option<&str>) {
        let _changes = CHANGES.lock();
        let mut settings = self.load_crew_settings();
        let scopes: Vec<String> = settings
            .first_mates
            .iter()
            .filter(|(_, id)| id.as_str() == crewmate_id)
            .map(|(s, _)| s.clone())
            .collect();
        if scopes.is_empty() {
            return;
        }
        for s in scopes {
            settings.first_mates.remove(&s);
            if let Some(name) = archived {
                settings.first_mate_archived.insert(s, name.to_string());
            }
        }
        if let Err(e) = self.save_crew_settings(&settings) {
            // i18n-ignore: log
            eprintln!("atlas crew: the first mate mark of {crewmate_id} was not taken off: {e}");
        }
    }

    /// Mark the archived first mate of `group` (`None`: of any scope) as told: the owner has been told, so the next message
    /// that names nobody asks without the reminder.
    pub fn told_first_mate_archived(&self, group: Option<&str>) {
        let _changes = CHANGES.lock();
        let mut settings = self.load_crew_settings();
        match group {
            Some(g) => settings.first_mate_archived.remove(g),
            None => {
                let had = !settings.first_mate_archived.is_empty();
                settings.first_mate_archived.clear();
                had.then_some(String::new())
            }
        };
        let _ = self.save_crew_settings(&settings);
    }
}
