//! Folders: the chats and crewmates of a project that a person keeps together, in `<hostd dir>/folders.json`. Only how
//! they are listed: a folder changes nothing of what is in it, and deleting one puts its things back in the list. A
//! crew server's groups (`crew::groups`) are the same idea for its crewmates and are shown the same way by clients;
//! their rules stay on the server.

use std::path::{Path, PathBuf};

use atlas_core::fs::{Mode, write_atomic};
use atlas_core::progress::{Coded, Failure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::server::Hub;

/// The capability `info.caps` lists on a hostd with these commands.
pub const CAP: &str = "folders";

pub const NOT_FOUND: &str = "folder.not_found";
pub const NAME_TAKEN: &str = "folder.name_taken";
pub const BAD_NAME: &str = "folder.bad_name";
pub const BAD_ITEM: &str = "folder.bad_item";
pub const BAD_LOOK: &str = "folder.bad_look";
pub const LIMIT: &str = "folder.limit";
pub const UNREADABLE: &str = "folder.unreadable";
pub const STORE: &str = "folder.store_failed";
pub const FORBIDDEN: &str = "folder.forbidden";

const NAME_MAX: usize = 60;
const FOLDERS_MAX: usize = 200;
const ITEMS_MAX: usize = 500;
const ITEM_MAX: usize = 200;

/// The colours and drawings a folder may have; clients draw them from their own theme.
pub const COLORS: [&str; 7] = ["gray", "red", "orange", "yellow", "green", "blue", "purple"];
pub const ICONS: [&str; 8] = [
    "folder", "star", "bug", "rocket", "flask", "book", "bolt", "heart",
];

/// The `project_folder_*` commands.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", content = "args", rename_all = "snake_case")]
pub enum Cmd {
    /// The folders of `project` (any folder inside it), or of every project, in the order the person keeps them.
    ProjectFolderList {
        #[serde(default)]
        project: Option<PathBuf>,
    },
    /// A new folder of `project`, last, with `items` moved into it.
    ProjectFolderCreate {
        project: PathBuf,
        name: String,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        items: Vec<String>,
    },
    /// Rename, recolour, collapse or move (`position` among the folders of its project) a folder. An empty `color` or
    /// `icon` takes it away.
    ProjectFolderUpdate {
        id: String,
        #[serde(default)]
        name: Option<String>,
        #[serde(default)]
        color: Option<String>,
        #[serde(default)]
        icon: Option<String>,
        #[serde(default)]
        collapsed: Option<bool>,
        #[serde(default)]
        position: Option<usize>,
    },
    /// Put `item` (`chat:<conversation>` or `crewmate:<server>/<id>`) in `folder`, or back in the list without one.
    ProjectFolderPut {
        item: String,
        #[serde(default)]
        folder: Option<String>,
    },
    /// Pin `item` of `project` (shown first, also while closed), or take the pin away. `project_folder_list` replies
    /// them as `pins`.
    ProjectFolderPin {
        project: PathBuf,
        item: String,
        pinned: bool,
    },
    /// Delete a folder; what is in it goes back to the list. Replies `{folder, position}`, which `restore` takes.
    ProjectFolderDelete {
        /// Which one.
        id: String,
    },
    /// Undo a delete.
    ProjectFolderRestore {
        /// The `folder` of the delete's reply.
        folder: Value,
        position: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Folder {
    pub id: String,
    pub project: PathBuf,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default)]
    pub collapsed: bool,
    #[serde(default)]
    pub items: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Pin {
    project: PathBuf,
    item: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Book {
    #[serde(default)]
    folders: Vec<Folder>,
    /// In the order they were pinned.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pins: Vec<Pin>,
}

fn fail(code: &'static str, args: Value, why: impl Into<String>) -> Failure {
    Coded::new(code, args, why.into()).into()
}

fn not_found(id: &str) -> Failure {
    fail(NOT_FOUND, json!({"id": id}), format!("no folder {id}"))
}

fn file(hub: &Hub) -> PathBuf {
    hub.dir.join("folders.json")
}

/// A missing file is no folders; one that cannot be read is said, and never written over.
fn load(hub: &Hub) -> Result<Book, Failure> {
    let unreadable = |why: String| {
        fail(
            UNREADABLE,
            json!({"path": file(hub)}),
            format!("cannot read {}: {why}", file(hub).display()),
        )
    };
    match std::fs::read(file(hub)) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| unreadable(e.to_string())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Book::default()),
        Err(e) => Err(unreadable(e.to_string())),
    }
}

fn save(hub: &Hub, book: &Book) -> Result<(), Failure> {
    let bytes = serde_json::to_vec_pretty(book).unwrap_or_default();
    write_atomic(&file(hub), &bytes, Mode::OwnerOnly)
        .map_err(|e| fail(STORE, json!({}), format!("cannot keep the folders: {e}")))
}

/// One name for a project wherever it is asked from: its main checkout.
pub(crate) fn project_of(dir: &Path) -> PathBuf {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    use crate::agents::place;
    place::checkout(&dir)
        .map(|root| place::main_checkout(&root).unwrap_or(root))
        .unwrap_or(dir)
}

fn name_of(book: &Book, project: &Path, id: Option<&str>, name: &str) -> Result<String, Failure> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() || name.chars().count() > NAME_MAX {
        return Err(fail(
            BAD_NAME,
            json!({"max": NAME_MAX}),
            format!("a folder's name has 1 to {NAME_MAX} characters"),
        ));
    }
    let lower = name.to_lowercase();
    if book.folders.iter().any(|f| {
        f.project == project && Some(f.id.as_str()) != id && f.name.to_lowercase() == lower
    }) {
        return Err(fail(
            NAME_TAKEN,
            json!({"name": name}),
            format!("a folder named {name} already exists"),
        ));
    }
    Ok(name)
}

/// `Some("")` takes the colour or drawing away.
fn look_of(value: Option<String>, known: &[&str]) -> Result<Option<String>, Failure> {
    match value {
        None => Ok(None),
        Some(v) if v.is_empty() => Ok(None),
        Some(v) if known.contains(&v.as_str()) => Ok(Some(v)),
        Some(v) => Err(fail(
            BAD_LOOK,
            json!({"value": v, "known": known}),
            format!("no look {v}: {}", known.join(", ")),
        )),
    }
}

fn check_item(item: &str) -> Result<(), Failure> {
    let ok = item.len() <= ITEM_MAX
        && ["chat:", "crewmate:"]
            .iter()
            .any(|p| item.strip_prefix(p).is_some_and(|rest| !rest.is_empty()));
    ok.then_some(()).ok_or_else(|| {
        fail(
            BAD_ITEM,
            json!({"item": item}),
            "a folder holds chats (chat:<conversation>) and crewmates (crewmate:<server>/<id>)",
        )
    })
}

/// `items` into the folder at `at`, out of any other: one thing is in one folder at most.
fn put_in(book: &mut Book, at: Option<usize>, items: &[String]) -> Result<(), Failure> {
    for item in items {
        check_item(item)?;
    }
    for f in &mut book.folders {
        f.items.retain(|i| !items.contains(i));
    }
    if let Some(at) = at {
        let f = &mut book.folders[at];
        for item in items {
            if !f.items.contains(item) {
                f.items.push(item.clone());
            }
        }
        if f.items.len() > ITEMS_MAX {
            return Err(fail(
                LIMIT,
                json!({"max": ITEMS_MAX}),
                format!("a folder holds {ITEMS_MAX} things at most"),
            ));
        }
    }
    Ok(())
}

/// Insert `folder` so that it is the `position`th of its project's.
fn place(book: &mut Book, folder: Folder, position: usize) {
    let at = book
        .folders
        .iter()
        .enumerate()
        .filter(|(_, f)| f.project == folder.project)
        .nth(position)
        .map_or(book.folders.len(), |(i, _)| i);
    book.folders.insert(at, folder);
}

fn find(book: &Book, id: &str) -> Result<usize, Failure> {
    book.folders
        .iter()
        .position(|f| f.id == id)
        .ok_or_else(|| not_found(id))
}

fn wire(folder: &Folder) -> Value {
    serde_json::to_value(folder).unwrap_or_default()
}

/// `ProjectFolderCreate`
fn create(
    book: &mut Book,
    project: &Path,
    name: &str,
    color: Option<String>,
    icon: Option<String>,
    items: &[String],
) -> Result<Value, Failure> {
    if !project.is_dir() {
        return Err(fail(
            NOT_FOUND,
            json!({"project": project}),
            format!("{} is not a folder on this computer", project.display()),
        ));
    }
    let project = project_of(project);
    if book.folders.len() >= FOLDERS_MAX {
        return Err(fail(
            LIMIT,
            json!({"max": FOLDERS_MAX}),
            format!("there are {FOLDERS_MAX} folders already: delete one"),
        ));
    }
    let folder = Folder {
        id: atlas_core::sys::random_hex(4).map_err(|e| Failure::from(e.to_string()))?,
        name: name_of(book, &project, None, name)?,
        project,
        color: look_of(color, &COLORS)?,
        icon: look_of(icon, &ICONS)?,
        collapsed: false,
        items: Vec::new(),
    };
    book.folders.push(folder);
    let at = book.folders.len() - 1;
    put_in(book, Some(at), items)?;
    Ok(wire(&book.folders[at]))
}

/// `ProjectFolderList`
fn list(book: &Book, project: Option<PathBuf>) -> Result<Value, Failure> {
    let project = project.map(|p| project_of(&p));
    let of = |of: &PathBuf| project.as_ref().is_none_or(|p| of == p);
    let folders: Vec<Value> = book
        .folders
        .iter()
        .filter(|f| of(&f.project))
        .map(wire)
        .collect();
    let pins: Vec<&str> = book
        .pins
        .iter()
        .filter(|p| of(&p.project))
        .map(|p| p.item.as_str())
        .collect();
    Ok(json!({ "folders": folders, "pins": pins }))
}

/// `ProjectFolderPin`
fn pin(book: &mut Book, project: &Path, item: &str, pinned: bool) -> Result<Value, Failure> {
    check_item(item)?;
    let had = book.pins.iter().any(|p| p.item == item);
    if !pinned {
        book.pins.retain(|p| p.item != item);
    } else if !had {
        if book.pins.len() >= ITEMS_MAX {
            return Err(fail(
                LIMIT,
                json!({"max": ITEMS_MAX}),
                format!("{ITEMS_MAX} things are pinned already: unpin one"),
            ));
        }
        book.pins.push(Pin {
            project: project_of(project),
            item: item.to_string(),
        });
    }
    Ok(json!({"item": item, "pinned": pinned}))
}

pub(crate) fn handle(hub: &Hub, cmd: Cmd, origin: &str) -> Result<Value, Failure> {
    if origin.starts_with("crewmate:") {
        return Err(fail(
            FORBIDDEN,
            json!({}),
            "a crewmate cannot see or change the person's folders",
        ));
    }
    if let Cmd::ProjectFolderList { project } = cmd {
        return list(&load(hub)?, project);
    }
    // Read, change, write: one at a time.
    let _writing = hub.folders.lock();
    let mut book = load(hub)?;
    let reply = match cmd {
        Cmd::ProjectFolderList { .. } => unreachable!("answered above"),
        Cmd::ProjectFolderCreate {
            project,
            name,
            color,
            icon,
            items,
        } => create(&mut book, &project, &name, color, icon, &items)?,
        Cmd::ProjectFolderUpdate {
            id,
            name,
            color,
            icon,
            collapsed,
            position,
        } => {
            let at = find(&book, &id)?;
            let mut folder = book.folders[at].clone();
            if let Some(name) = name {
                folder.name = name_of(&book, &folder.project, Some(&id), &name)?;
            }
            if color.is_some() {
                folder.color = look_of(color, &COLORS)?;
            }
            if icon.is_some() {
                folder.icon = look_of(icon, &ICONS)?;
            }
            folder.collapsed = collapsed.unwrap_or(folder.collapsed);
            let reply = wire(&folder);
            match position {
                Some(position) => {
                    book.folders.remove(at);
                    place(&mut book, folder, position);
                }
                None => book.folders[at] = folder,
            }
            reply
        }
        Cmd::ProjectFolderPut { item, folder } => {
            let at = folder.map(|id| find(&book, &id)).transpose()?;
            put_in(&mut book, at, std::slice::from_ref(&item))?;
            json!({"item": item, "folder": at.map(|at| book.folders[at].id.clone())})
        }
        Cmd::ProjectFolderPin {
            project,
            item,
            pinned,
        } => pin(&mut book, &project, &item, pinned)?,
        Cmd::ProjectFolderDelete { id } => {
            let at = find(&book, &id)?;
            let folder = book.folders.remove(at);
            let position = book.folders[..at]
                .iter()
                .filter(|f| f.project == folder.project)
                .count();
            json!({"folder": wire(&folder), "position": position})
        }
        Cmd::ProjectFolderRestore { folder, position } => {
            let mut folder: Folder = serde_json::from_value(folder)
                .map_err(|e| fail(BAD_ITEM, json!({}), format!("not a folder: {e}")))?;
            if book.folders.iter().any(|f| f.id == folder.id) {
                return Ok(wire(&folder));
            }
            folder.name = name_of(&book, &folder.project, None, &folder.name)?;
            // What was put elsewhere since the delete stays there.
            folder.items.retain(|i| {
                check_item(i).is_ok() && !book.folders.iter().any(|f| f.items.contains(i))
            });
            let reply = wire(&folder);
            place(&mut book, folder, position);
            reply
        }
    };
    save(hub, &book)?;
    hub.broadcast(json!({"ev": "folders_changed", "event": "folders_changed"}).to_string());
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Rig {
        dir: tempfile::TempDir,
        hub: std::sync::Arc<Hub>,
    }

    impl Rig {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
            std::fs::create_dir_all(dir.path().join("work")).unwrap();
            Self { dir, hub }
        }

        fn call(&self, cmd: &str, args: Value) -> Result<Value, String> {
            let cmd: Cmd = serde_json::from_value(json!({"cmd": cmd, "args": args})).unwrap();
            handle(&self.hub, cmd, "desktop").map_err(|f| match f {
                Failure::Coded(c) => c.code.to_string(),
                Failure::Text(t) => t,
            })
        }

        fn names(&self) -> Vec<(String, Vec<String>)> {
            let v = self
                .call(
                    "project_folder_list",
                    json!({"project": self.dir.path().join("work")}),
                )
                .unwrap();
            serde_json::from_value::<Vec<Folder>>(v["folders"].clone())
                .unwrap()
                .into_iter()
                .map(|f| (f.name, f.items))
                .collect()
        }

        fn create(&self, name: &str, items: &[&str]) -> String {
            let v = self
                .call(
                    "project_folder_create",
                    json!({"project": self.dir.path().join("work"), "name": name, "items": items}),
                )
                .unwrap();
            v["id"].as_str().unwrap().into()
        }
    }

    #[tokio::test]
    async fn a_thing_is_in_one_folder_and_deleting_one_puts_it_back_with_undo() {
        let rig = Rig::new();
        let shop = rig.create("Shop", &["chat:a", "crewmate:local/rui"]);
        let bugs = rig.create("Bugs", &[]);
        rig.call(
            "project_folder_put",
            json!({"item": "chat:a", "folder": bugs}),
        )
        .unwrap();
        assert_eq!(
            rig.names(),
            [
                ("Shop".into(), vec!["crewmate:local/rui".to_string()]),
                ("Bugs".into(), vec!["chat:a".to_string()]),
            ]
        );
        let gone = rig
            .call("project_folder_delete", json!({"id": shop}))
            .unwrap();
        assert_eq!(rig.names().len(), 1);
        // Moved into another folder before the undo: it stays where the person put it.
        rig.call(
            "project_folder_put",
            json!({"item": "crewmate:local/rui", "folder": bugs}),
        )
        .unwrap();
        rig.call("project_folder_restore", gone).unwrap();
        assert_eq!(
            rig.names(),
            [
                ("Shop".into(), vec![]),
                (
                    "Bugs".into(),
                    vec!["chat:a".to_string(), "crewmate:local/rui".to_string()]
                ),
            ]
        );
    }

    #[tokio::test]
    async fn a_pin_is_kept_once_across_restarts_and_taken_away() {
        let rig = Rig::new();
        let project = rig.dir.path().join("work");
        let pin = |rig: &Rig, item: &str, pinned: bool| {
            rig.call(
                "project_folder_pin",
                json!({"project": project, "item": item, "pinned": pinned}),
            )
        };
        pin(&rig, "chat:a", true).unwrap();
        pin(&rig, "chat:b", true).unwrap();
        pin(&rig, "chat:a", true).unwrap();
        assert_eq!(pin(&rig, "file:/etc", true).unwrap_err(), BAD_ITEM);
        let pins = |rig: &Rig| {
            rig.call("project_folder_list", json!({"project": project}))
                .unwrap()["pins"]
                .clone()
        };
        assert_eq!(pins(&rig), json!(["chat:a", "chat:b"]));
        let Rig { dir, hub } = rig;
        drop(hub);
        let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
        let rig = Rig { dir, hub };
        assert_eq!(pins(&rig), json!(["chat:a", "chat:b"]));
        rig.call(
            "project_folder_pin",
            json!({"project": project, "item": "chat:a", "pinned": false}),
        )
        .unwrap();
        assert_eq!(pins(&rig), json!(["chat:b"]));
    }

    #[tokio::test]
    async fn folders_keep_their_order_and_survive_the_daemon() {
        let rig = Rig::new();
        rig.create("One", &[]);
        rig.create("Two", &[]);
        let three = rig.create("Three", &[]);
        rig.call("project_folder_update", json!({"id": three, "position": 0}))
            .unwrap();
        let Rig { dir, hub } = rig;
        // The daemon ends before the next one starts: Windows holds its lock against the same process too.
        drop(hub);
        let hub = Hub::scratch(&dir.path().join("hostd")).unwrap();
        let again = Rig { dir, hub };
        let names: Vec<String> = again.names().into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["Three", "One", "Two"]);
    }

    #[tokio::test]
    async fn a_taken_or_empty_name_and_a_stray_item_are_refused_with_a_code() {
        let rig = Rig::new();
        rig.create("Shop", &[]);
        let project = rig.dir.path().join("work");
        let refused = |args: Value| rig.call("project_folder_create", args).unwrap_err();
        assert_eq!(
            refused(json!({"project": project, "name": " shop "})),
            NAME_TAKEN
        );
        assert_eq!(refused(json!({"project": project, "name": "  "})), BAD_NAME);
        assert_eq!(
            refused(json!({"project": project, "name": "x", "items": ["file:/etc"]})),
            BAD_ITEM
        );
        assert_eq!(
            refused(json!({"project": project, "name": "x", "color": "#fff"})),
            BAD_LOOK
        );
        assert_eq!(rig.names().len(), 1);
    }

    #[tokio::test]
    async fn a_file_that_cannot_be_read_is_never_written_over() {
        let rig = Rig::new();
        std::fs::write(rig.hub.dir.join("folders.json"), "{not json").unwrap();
        let got = rig.call(
            "project_folder_create",
            json!({"project": rig.dir.path().join("work"), "name": "x"}),
        );
        assert_eq!(got.unwrap_err(), UNREADABLE);
        assert_eq!(
            std::fs::read_to_string(rig.hub.dir.join("folders.json")).unwrap(),
            "{not json"
        );
    }

    #[tokio::test]
    async fn a_crewmate_sees_no_folders() {
        let rig = Rig::new();
        let cmd: Cmd =
            serde_json::from_value(json!({"cmd": "project_folder_list", "args": {}})).unwrap();
        assert!(handle(&rig.hub, cmd, "crewmate:rui").is_err());
    }
}
