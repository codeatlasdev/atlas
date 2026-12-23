//! stub
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub(crate) use super::registry::{Entry, edit_at, load_at};

#[derive(Default)]
pub struct Options {
    pub apply: bool,
    pub auto: bool,
    pub projects: bool,
    pub removable: Vec<PathBuf>,
}
#[derive(Debug, Default)]
pub struct Item {
    pub id: String,
}
#[derive(Debug, Default)]
pub struct Report {
    pub removed: Vec<Item>,
    pub moved: Vec<Item>,
    pub added: Vec<Item>,
    pub kept: Vec<Item>,
}
pub fn gather_local(_: &[Entry]) -> HashMap<String, String> {
    HashMap::new()
}
/// Today's `take_missing`.
pub fn run(p: &Path, _: &HashMap<String, String>, o: &Options) -> Result<Report, String> {
    edit_at(p, |entries| {
        let mut gone: Vec<String> = entries
            .iter()
            .filter(|e| e.host.is_none() && !Path::new(&e.root).is_dir())
            .map(|e| e.id.clone())
            .collect();
        let orphans: Vec<String> = entries
            .iter()
            .filter(|e| e.parent.as_ref().is_some_and(|p| gone.contains(p)) && !gone.contains(&e.id))
            .map(|e| e.id.clone())
            .collect();
        gone.extend(orphans);
        let report = Report {
            removed: gone.iter().map(|id| Item { id: id.clone() }).collect(),
            ..Report::default()
        };
        if o.apply {
            entries.retain(|e| !gone.contains(&e.id));
        }
        Ok(report)
    })
}
pub fn undo(_: &Path, _: Option<u64>) -> Result<Report, String> {
    Ok(Report::default())
}

#[cfg(test)]
mod tests;
