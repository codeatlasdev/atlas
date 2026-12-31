//! The rules of `~/.atlas/desktop/workspace.json` (the page's `Doc`, `apps/desktop/src/lib/stores/workspaceTypes.ts`).
//! The one copy of them: the app loads the file through [`SPEC`], so does `atlas doctor --data`.
//!
//! What decides whether the file is a workspace at all is the shape of the known keys (absent is fine, an unknown key
//! is kept). Then it is mended, never dropping a tab:
//! - two worktrees or groups with one id are one (later fields win, a group's tabs are the union);
//! - an identical tab listed twice is one; a different tab under a taken id gets `id~2`;
//! - the worktrees of one project share one window: panes, layout and history are kept under the main checkout's id
//!   ([`one_window`] joins what an older app saved per worktree; that app takes them apart again, losing no tab);
//! - every tab is in exactly one group of its window, in that group's `order`, once;
//! - a layout keeps only well-formed nodes, each group once; a group with tabs that lost its place gives them to the
//!   first pane, and a layout with nothing left is removed (it is created again on selection).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use super::{Fix, Spec, Unusable};

pub const VERSION: u64 = 1;

pub const SPEC: Spec = Spec {
    repair,
    empty: || Value::Null,
    pretty: false,
};

/// `<base>/desktop/workspace.json` (`base` = `~/.atlas`).
pub fn path_in(base: &Path) -> PathBuf {
    base.join("desktop").join("workspace.json")
}

type Obj = Map<String, Value>;

#[derive(Clone, Copy)]
enum Of {
    Object,
    String,
    List,
}

/// Why `doc` is not a workspace.
fn shape_error(doc: &Obj) -> Option<String> {
    if doc.get("version").is_some_and(|v| !v.is_number()) {
        return Some("version: expected a number".into());
    }
    if doc
        .get("selected")
        .is_some_and(|v| !(v.is_null() || v.is_string()))
    {
        return Some("selected: expected a string or null".into());
    }
    for (key, needs_id) in [
        ("worktrees", true),
        ("tabs", true),
        ("groups", true),
        ("feed", false),
    ] {
        let Some(v) = doc.get(key) else { continue };
        let Some(list) = v.as_array() else {
            return Some(format!("{key}: expected a list"));
        };
        if list
            .iter()
            .any(|x| !x.is_object() || (needs_id && !x["id"].is_string()))
        {
            let with = if needs_id { " with an id" } else { "" };
            return Some(format!("{key}: expected a list of objects{with}"));
        }
    }
    if doc.get("recentWorktrees").is_some_and(|v| {
        v.as_array()
            .is_none_or(|a| a.iter().any(|x| !x.is_string()))
    }) {
        return Some("recentWorktrees: expected a list of strings".into());
    }
    for (key, of) in [
        ("layouts", Of::Object),
        ("focusedGroup", Of::String),
        ("bottomGroup", Of::String),
        ("recentTabs", Of::List),
        ("diffComments", Of::List),
        ("commitDrafts", Of::Object),
        ("urlHistory", Of::List),
        ("closed", Of::List),
        ("gone", Of::Object),
    ] {
        let Some(v) = doc.get(key) else { continue };
        let Some(map) = v.as_object() else {
            return Some(format!("{key}: expected an object"));
        };
        let (ok, what): (fn(&Value) -> bool, _) = match of {
            Of::Object => (Value::is_object, "objects"),
            Of::String => (Value::is_string, "strings"),
            Of::List => (Value::is_array, "lists"),
        };
        if !map.values().all(ok) {
            return Some(format!("{key}: expected an object of {what}"));
        }
    }
    None
}

fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

fn list_of<'a>(doc: &'a mut Obj, key: &str) -> Option<&'a mut Vec<Value>> {
    doc.get_mut(key).and_then(Value::as_array_mut)
}

/// Every item once, by `key`; `merge` puts a repeat into the first.
fn dedupe(
    list: &mut Vec<Value>,
    key: impl Fn(&Value) -> String,
    code: &'static str,
    fixes: &mut Vec<Fix>,
    mut merge: impl FnMut(&mut Value, Value),
) {
    let mut at: HashMap<String, usize> = HashMap::with_capacity(list.len());
    let mut out: Vec<Value> = Vec::with_capacity(list.len());
    for item in list.drain(..) {
        match at.get(&key(&item)) {
            Some(&i) => {
                fixes.push(Fix::new(code, key(&item)));
                merge(&mut out[i], item);
            }
            None => {
                at.insert(key(&item), out.len());
                out.push(item);
            }
        }
    }
    *list = out;
}

fn by_id(v: &Value) -> String {
    str_of(v, "id").unwrap_or_default().to_string()
}

fn by_value(v: &Value) -> String {
    v.as_str().map_or_else(|| v.to_string(), str::to_string)
}

/// Later fields win.
fn spread(kept: &mut Value, next: Value) {
    if let (Some(kept), Value::Object(next)) = (kept.as_object_mut(), next) {
        kept.extend(next);
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_string))
        .collect()
}

fn unique_tabs(tabs: &mut Vec<Value>, fixes: &mut Vec<Fix>) {
    let mut seen: HashMap<String, usize> = HashMap::with_capacity(tabs.len());
    let mut out: Vec<Value> = Vec::with_capacity(tabs.len());
    'tabs: for mut tab in tabs.drain(..) {
        let own = by_id(&tab);
        let mut id = own.clone();
        let mut n = 2;
        while let Some(&taken) = seen.get(&id) {
            tab["id"] = Value::String(id.clone());
            if out[taken] == tab {
                fixes.push(Fix::new("duplicate_tab", own));
                continue 'tabs;
            }
            id = format!("{own}~{n}");
            n += 1;
        }
        if id != own {
            fixes.push(Fix::new("renamed_tab", id.clone()));
        }
        tab["id"] = Value::String(id.clone());
        seen.insert(id, out.len());
        out.push(tab);
    }
    *tabs = out;
}

/// The well-formed part of a layout node; `used` collects the groups placed so far.
fn mend(
    node: &Value,
    groups: &HashMap<String, String>,
    worktree: &str,
    used: &mut HashSet<String>,
) -> Option<Value> {
    match str_of(node, "type") {
        Some("leaf") => {
            let id = str_of(node, "group")?;
            if groups.get(id).map(String::as_str) != Some(worktree) || !used.insert(id.to_string())
            {
                return None;
            }
            Some(node.clone())
        }
        Some("split") => {
            let first = mend(&node["first"], groups, worktree, used);
            let second = mend(&node["second"], groups, worktree, used);
            let (Some(first), Some(second)) = (first.clone(), second.clone()) else {
                return first.or(second);
            };
            let mut out = node.clone();
            out["dir"] = json!(if str_of(node, "dir") == Some("v") {
                "v"
            } else {
                "h"
            });
            if !node["ratio"].is_number() {
                out["ratio"] = json!(0.5);
            }
            out["first"] = first;
            out["second"] = second;
            Some(out)
        }
        _ => None,
    }
}

fn first_leaf(node: &Value) -> Option<&str> {
    match str_of(node, "type") {
        Some("leaf") => str_of(node, "group"),
        _ => first_leaf(node.get("first")?),
    }
}

fn repair(doc: &mut Value) -> Result<Vec<Fix>, Unusable> {
    let doc = match doc {
        // `null` is "no document".
        Value::Null => return Ok(Vec::new()),
        Value::Object(o) => o,
        _ => return Err(Unusable::Unreadable("expected a JSON object".into())),
    };
    if let Some(v) = doc.get("version").and_then(Value::as_u64)
        && v > VERSION
    {
        return Err(Unusable::Newer(v));
    }
    if let Some(why) = shape_error(doc) {
        return Err(Unusable::Unreadable(why));
    }
    let mut fixes = Vec::new();
    if let Some(l) = list_of(doc, "worktrees") {
        dedupe(l, by_id, "duplicate_worktree", &mut fixes, spread);
    }
    if let Some(l) = list_of(doc, "groups") {
        dedupe(l, by_id, "duplicate_group", &mut fixes, |kept, next| {
            let mut order = strings(kept.get("order"));
            order.extend(strings(next.get("order")));
            spread(kept, next);
            kept["order"] = json!(order);
        });
    }
    if let Some(l) = list_of(doc, "tabs") {
        unique_tabs(l, &mut fixes);
    }
    let same = |_: &mut Value, _| {};
    if let Some(l) = list_of(doc, "recentWorktrees") {
        dedupe(l, by_value, "duplicate_entry", &mut fixes, same);
    }
    let homes = homes(doc);
    one_window(doc, &homes, &mut fixes);
    // After the join: two windows of one project may both remember a tab.
    for (key, id) in [
        ("recentTabs", by_value as fn(&Value) -> String),
        ("urlHistory", by_value),
        ("diffComments", by_id),
    ] {
        for l in doc
            .get_mut(key)
            .and_then(Value::as_object_mut)
            .into_iter()
            .flat_map(Map::values_mut)
            .filter_map(Value::as_array_mut)
        {
            dedupe(l, id, "duplicate_entry", &mut fixes, same);
        }
    }
    place_tabs(doc, &homes, &mut fixes);
    Ok(fixes)
}

/// The window of each worktree: its project's main checkout (`homeOf` of `stores/windows.ts`).
fn homes(doc: &Obj) -> HashMap<String, String> {
    doc.get("worktrees")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|w| {
            let id = by_id(w);
            let repo = str_of(w, "repoId").filter(|r| !r.is_empty());
            let home = repo.unwrap_or(&id).to_string();
            (id, home)
        })
        .collect()
}

fn home_of<'a>(homes: &'a HashMap<String, String>, id: &'a str) -> &'a str {
    homes.get(id).map_or(id, String::as_str)
}

/// Join the windows an older app kept per worktree. The one used last keeps its panes; the tabs of the others lose
/// theirs here and [`place_tabs`] puts them at the end of its first pane.
fn one_window(doc: &mut Obj, homes: &HashMap<String, String>, fixes: &mut Vec<Fix>) {
    const PER_WINDOW: [&str; 5] = [
        "layouts",
        "focusedGroup",
        "bottomGroup",
        "recentTabs",
        "closed",
    ];
    let recent = strings(doc.get("recentWorktrees"));
    let mut olds: Vec<String> = PER_WINDOW
        .iter()
        .filter_map(|key| doc.get(*key).and_then(Value::as_object))
        .flat_map(|map| map.keys().cloned())
        .chain(
            doc.get("groups")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|g| str_of(g, "worktreeId").map(str::to_string)),
        )
        .collect();
    // The one used last first; what was never selected keeps the order of its name.
    olds.sort_by_cached_key(|id| {
        let at = recent.iter().position(|r| r == id);
        (at.unwrap_or(usize::MAX), id.clone())
    });
    olds.dedup();
    let mut windows: Vec<(String, Vec<String>)> = Vec::new();
    for id in olds {
        let home = home_of(homes, &id);
        match windows.iter_mut().find(|(h, _)| h == home) {
            Some((_, ids)) => ids.push(id),
            None => windows.push((home.to_string(), vec![id])),
        }
    }
    for (home, ids) in windows {
        if ids == [home.clone()] {
            continue;
        }
        fixes.push(Fix::new("one_window", home.clone()));
        // The panes of the first that has a layout; a window with none keeps only its history.
        let base = ids
            .iter()
            .find(|id| doc.get("layouts").is_some_and(|l| l.get(*id).is_some()))
            .unwrap_or(&ids[0])
            .clone();
        for key in ["layouts", "focusedGroup", "bottomGroup"] {
            let Some(map) = doc.get_mut(key).and_then(Value::as_object_mut) else {
                continue;
            };
            let kept = map.remove(&base);
            for id in &ids {
                map.remove(id);
            }
            if let Some(kept) = kept {
                map.insert(home.clone(), kept);
            }
        }
        join_lists(doc, "recentTabs", &home, ids.iter(), |_, tab| tab);
        // Newest last there.
        join_lists(doc, "closed", &home, ids.iter().rev(), |id, mut tab| {
            if let Some(tab) = tab.as_object_mut()
                && !tab.contains_key("worktreeId")
            {
                tab.insert("worktreeId".into(), json!(id));
            }
            tab
        });
        if let Some(groups) = list_of(doc, "groups") {
            groups.retain_mut(|g| {
                let of = str_of(g, "worktreeId").unwrap_or_default().to_string();
                if of == base {
                    g["worktreeId"] = json!(home);
                }
                of == base || !ids.contains(&of)
            });
        }
    }
}

/// `doc[key]` of `ids`, one after the other, under `home`.
fn join_lists<'a>(
    doc: &mut Obj,
    key: &str,
    home: &str,
    ids: impl Iterator<Item = &'a String>,
    each: impl Fn(&str, Value) -> Value,
) {
    let Some(map) = doc.get_mut(key).and_then(Value::as_object_mut) else {
        return;
    };
    let mut all = Vec::new();
    for id in ids {
        if let Some(Value::Array(list)) = map.remove(id) {
            all.extend(list.into_iter().map(|v| each(id, v)));
        }
    }
    if !all.is_empty() {
        map.insert(home.to_string(), Value::Array(all));
    }
}

/// Every tab in exactly one group that is on screen, listed once in that group's `order`.
fn place_tabs(doc: &mut Obj, homes: &HashMap<String, String>, fixes: &mut Vec<Fix>) {
    let mut groups: Vec<Value> = match doc.get_mut("groups").map(Value::take) {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    };
    let had_groups = doc.contains_key("groups");
    let mut index: HashMap<String, usize> = groups.iter().map(by_id).zip(0..).collect();
    let mut worktree_of: HashMap<String, String> = groups
        .iter()
        .map(|g| {
            (
                by_id(g),
                str_of(g, "worktreeId").unwrap_or_default().to_string(),
            )
        })
        .collect();
    let mut layouts: Obj = match doc.get_mut("layouts").map(Value::take) {
        Some(Value::Object(o)) => o,
        _ => Obj::new(),
    };
    let had_layouts = doc.contains_key("layouts");

    let mut placed = HashSet::new();
    let worktrees: Vec<String> = layouts.keys().cloned().collect();
    for worktree in worktrees {
        match mend(&layouts[&worktree], &worktree_of, &worktree, &mut placed) {
            Some(layout) if layout == layouts[&worktree] => {}
            Some(layout) => {
                fixes.push(Fix::new("layout", worktree.clone()));
                layouts.insert(worktree, layout);
            }
            None => {
                fixes.push(Fix::new("layout", worktree.clone()));
                layouts.remove(&worktree);
            }
        }
    }
    for id in doc
        .get("bottomGroup")
        .and_then(Value::as_object)
        .into_iter()
        .flat_map(Map::values)
        .filter_map(Value::as_str)
    {
        if index.contains_key(id) {
            placed.insert(id.to_string());
        }
    }

    // Where each tab goes: its own group when that one is on screen, else the first pane of its window.
    let mut home: HashMap<String, String> = HashMap::new();
    let mut tabs_of: HashMap<String, Vec<String>> = HashMap::new();
    for tab in list_of(doc, "tabs").into_iter().flatten() {
        let worktree = home_of(homes, str_of(tab, "worktreeId").unwrap_or_default()).to_string();
        let id = by_id(tab);
        let own = str_of(tab, "groupId").unwrap_or_default().to_string();
        let ours = worktree_of.get(&own) == Some(&worktree);
        let group = if ours && placed.contains(&own) {
            own.clone()
        } else if let Some(first) = layouts.get(&worktree).and_then(first_leaf) {
            first.to_string()
        } else {
            // No pane at all: its own group (or any of the worktree's) becomes the only one.
            let group = if ours {
                own.clone()
            } else if let Some(g) = groups
                .iter()
                .find(|g| str_of(g, "worktreeId") == Some(&worktree))
            {
                by_id(g)
            } else {
                let group = format!("{worktree}~group");
                index.insert(group.clone(), groups.len());
                worktree_of.insert(group.clone(), worktree.clone());
                groups.push(
                    json!({"id": group, "worktreeId": worktree, "activeTab": null, "order": []}),
                );
                group
            };
            layouts.insert(worktree.clone(), json!({"type": "leaf", "group": group}));
            fixes.push(Fix::new("layout", worktree.clone()));
            placed.insert(group.clone());
            group
        };
        if group != own {
            fixes.push(Fix::new("orphan_tab", id.clone()));
            tab["groupId"] = json!(group);
        }
        home.insert(id.clone(), group.clone());
        tabs_of.entry(group).or_default().push(id);
    }

    for g in &mut groups {
        let gid = by_id(g);
        let mut order = strings(g.get("order"));
        let mut known = HashSet::new();
        order.retain(|t| home.get(t) == Some(&gid) && known.insert(t.clone()));
        for t in tabs_of.get(&gid).into_iter().flatten() {
            if known.insert(t.clone()) {
                order.push(t.clone());
            }
        }
        let order_value = json!(order);
        if g.get("order") != Some(&order_value) {
            g["order"] = order_value;
            fixes.push(Fix::new("order", gid.clone()));
        }
        let active = str_of(g, "activeTab");
        if active.is_none_or(|a| home.get(a) != Some(&gid)) {
            let next = json!(order.first());
            if g.get("activeTab") != Some(&next) {
                g["activeTab"] = next;
                fixes.push(Fix::new("active_tab", gid.clone()));
            }
        }
    }

    if had_groups || !groups.is_empty() {
        doc.insert("groups".into(), Value::Array(groups));
    }
    if had_layouts || !layouts.is_empty() {
        doc.insert("layouts".into(), Value::Object(layouts));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Regression: a workspace.json with a group with no `order`, a layout `{}` or two tabs with one id showed the
    // Workbench error card on every launch.
    #[test]
    fn a_damaged_workspace_of_the_right_shape_is_mended_keeping_every_tab() {
        let tab = |id: &str, extra: Value| {
            let mut t = json!({"id": id, "worktreeId": "w1", "groupId": "g1", "kind": "editor", "label": id});
            t.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            t
        };
        let mut doc = json!({
            "version": 1,
            "worktrees": [{"id": "w1", "name": "p"}, {"id": "w2", "name": "q"}, {"id": "w1", "name": "renamed"}],
            // `a` twice, identical: one tab. `b` twice with different files: two tabs.
            "tabs": [
                tab("a", json!({})), tab("a", json!({})),
                tab("b", json!({"path": "x"})), tab("b", json!({"path": "y"})),
                tab("c", json!({"groupId": "gone"})),
            ],
            "groups": [
                {"id": "g1", "worktreeId": "w1", "activeTab": "zz"},
                {"id": "g2", "worktreeId": "w2", "order": "x", "activeTab": null},
            ],
            "layouts": {
                "w1": {"type": "split", "dir": "h", "ratio": "x", "first": {"type": "leaf", "group": "g1"}, "second": {}},
                "w2": {},
            },
            "recentWorktrees": ["w1", "w1"],
            "urlHistory": {"w1": ["u", "u"]},
        });
        assert!(!repair(&mut doc).unwrap().is_empty());
        assert_eq!(
            doc["worktrees"],
            json!([{"id": "w1", "name": "renamed"}, {"id": "w2", "name": "q"}])
        );
        let tabs: Vec<_> = doc["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| {
                (
                    t["id"].as_str().unwrap(),
                    t["path"].as_str(),
                    t["groupId"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            tabs,
            [
                ("a", None, "g1"),
                ("b", Some("x"), "g1"),
                ("b~2", Some("y"), "g1"),
                ("c", None, "g1")
            ]
        );
        assert_eq!(
            doc["groups"][0],
            json!({"id": "g1", "worktreeId": "w1", "activeTab": "a", "order": ["a", "b", "b~2", "c"]})
        );
        assert_eq!(
            doc["layouts"],
            json!({"w1": {"type": "leaf", "group": "g1"}})
        );
        assert_eq!(doc["recentWorktrees"], json!(["w1"]));
        assert_eq!(doc["urlHistory"]["w1"], json!(["u"]));
        assert_eq!(
            repair(&mut doc).unwrap(),
            [],
            "a second pass changes nothing"
        );
    }

    // Every worktree had a window of its own: a conversation was "inside" one, out of sight from the others.
    #[test]
    fn the_windows_of_a_projects_worktrees_become_one_without_losing_a_tab() {
        let tab = |id: &str, at: &str, group: &str| json!({"id": id, "worktreeId": at, "groupId": group, "kind": "chat", "label": id});
        let group = |id: &str, at: &str, order: &[&str]| json!({"id": id, "worktreeId": at, "activeTab": order[0], "order": order});
        let leaf = |g: &str| json!({"type": "leaf", "group": g});
        let split = json!({"type": "split", "dir": "h", "ratio": 0.4, "first": leaf("g-a1"), "second": leaf("g-a2")});
        let mut doc = json!({
            "version": 1,
            "worktrees": [
                {"id": "shop", "repoId": "shop"}, {"id": "wt-a", "repoId": "shop"}, {"id": "wt-b", "repoId": "shop"},
                {"id": "blog", "repoId": "blog"},
            ],
            "tabs": [
                tab("panel", "shop", "g-m"), tab("main", "shop", "g-m"), tab("a1", "wt-a", "g-a1"),
                tab("a2", "wt-a", "g-a2"), tab("b", "wt-b", "g-b"), tab("post", "blog", "g-blog"),
            ],
            "groups": [
                group("g-m", "shop", &["panel", "main"]), group("g-a1", "wt-a", &["a1"]),
                group("g-a2", "wt-a", &["a2"]), group("g-b", "wt-b", &["b"]), group("g-blog", "blog", &["post"]),
            ],
            "layouts": {"shop": leaf("g-m"), "wt-a": split, "wt-b": leaf("g-b"), "blog": leaf("g-blog")},
            "focusedGroup": {"shop": "g-m", "wt-a": "g-a2", "wt-b": "g-b", "blog": "g-blog"},
            "recentWorktrees": ["wt-a", "blog", "shop"],
            "recentTabs": {"shop": ["main"], "wt-a": ["a2", "a1"], "wt-b": ["b"]},
            "closed": {"shop": [{"kind": "editor", "path": "x"}], "wt-a": [{"kind": "editor", "path": "y"}]},
        });
        assert!(!repair(&mut doc).unwrap().is_empty());
        assert_eq!(
            doc["layouts"],
            json!({"shop": split, "blog": leaf("g-blog")})
        );
        assert_eq!(
            doc["groups"],
            json!([
                {"id": "g-a1", "worktreeId": "shop", "activeTab": "a1", "order": ["a1", "panel", "main", "b"]},
                {"id": "g-a2", "worktreeId": "shop", "activeTab": "a2", "order": ["a2"]},
                {"id": "g-blog", "worktreeId": "blog", "activeTab": "post", "order": ["post"]},
            ])
        );
        assert_eq!(
            doc["focusedGroup"],
            json!({"shop": "g-a2", "blog": "g-blog"})
        );
        assert_eq!(
            doc["recentTabs"],
            json!({"shop": ["a2", "a1", "main", "b"]})
        );
        assert_eq!(
            doc["closed"]["shop"],
            json!([
                {"kind": "editor", "path": "x", "worktreeId": "shop"},
                {"kind": "editor", "path": "y", "worktreeId": "wt-a"},
            ])
        );
        let at: Vec<_> = doc["tabs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["worktreeId"].as_str().unwrap())
            .collect();
        assert_eq!(
            at,
            ["shop", "shop", "wt-a", "wt-a", "wt-b", "blog"],
            "a tab still says where it runs"
        );
        assert_eq!(
            repair(&mut doc).unwrap(),
            [],
            "a second pass changes nothing"
        );
    }

    // New app, then an older one, then the new one: the older one notes a tab under its worktree too. Listed twice, the
    // Ctrl+Tab list could not be drawn.
    #[test]
    fn a_tab_two_windows_remember_is_remembered_once() {
        let tab = |id: &str, at: &str| json!({"id": id, "worktreeId": at, "groupId": "g", "kind": "editor", "label": id});
        let mut doc = json!({
            "version": 1,
            "worktrees": [{"id": "shop", "repoId": "shop"}, {"id": "fix", "repoId": "shop"}],
            "tabs": [tab("a", "fix"), tab("main", "shop")],
            "groups": [{"id": "g", "worktreeId": "shop", "activeTab": "a", "order": ["main", "a"]}],
            "layouts": {"shop": {"type": "leaf", "group": "g"}},
            "recentWorktrees": ["fix", "shop"],
            "recentTabs": {"shop": ["a", "main"], "fix": ["a"]},
        });
        repair(&mut doc).unwrap();
        assert_eq!(doc["recentTabs"], json!({"shop": ["a", "main"]}));
        assert_eq!(repair(&mut doc).unwrap(), []);
    }

    #[test]
    fn what_is_not_a_workspace_is_told_apart_from_a_newer_one() {
        for bad in [
            json!([]),
            json!(7),
            json!({"tabs": "x"}),
            json!({"worktrees": [5]}),
            json!({"layouts": []}),
            json!({"tabs": [{"worktreeId": "w"}]}),
            json!({"selected": 3}),
            json!({"closed": {"w": "x"}}),
        ] {
            assert!(
                matches!(repair(&mut bad.clone()), Err(Unusable::Unreadable(_))),
                "{bad}"
            );
        }
        assert_eq!(
            repair(&mut json!({"version": 2, "tabs": "x"})),
            Err(Unusable::Newer(2))
        );
        assert_eq!(
            repair(&mut json!({"extraKeyFromANewerApp": [1]})),
            Ok(vec![])
        );
        assert_eq!(repair(&mut Value::Null), Ok(vec![]));
    }
}
