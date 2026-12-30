//! Crew groups (#804) on real files: what a group is on disk, who is in it, and what a hostd of an
//! older version (which knows neither) leaves alone when it rewrites a crewmate or `crew.json`.

use super::groups::{
    Group, GroupError, MAX_GROUP_NAME, MAX_PROJECTS, normalize_projects, normalize_repo_url,
};
use super::*;

fn crewmate(id: &str, name: &str) -> Crewmate {
    serde_json::from_value(serde_json::json!({
        "id": id, "name": name, "role": "r", "agent": "claude", "approval": "ask", "created_at": 7,
    }))
    .unwrap()
}

fn store_with(ids: &[&str]) -> (tempfile::TempDir, CrewStore) {
    let t = tempfile::tempdir().unwrap();
    let s = CrewStore::new(t.path());
    for id in ids {
        s.save_crewmate(&crewmate(id, &format!("mate {id}")))
            .unwrap();
    }
    (t, s)
}

fn urls(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

// Two groups on one server, each with its members: the listing says who is where, oldest group first,
// and a crewmate that never joined one is in neither (it is in the implicit default group).
#[test]
fn two_groups_list_with_their_members_and_the_rest_stay_in_the_default_group() {
    let (_t, s) = store_with(&["a", "b", "c", "d"]);
    let alpha = s
        .create_group("Alpha", &urls(&["https://github.com/acme/alpha"]))
        .unwrap();
    let beta = s.create_group("Beta", &[]).unwrap();
    s.assign_group("a", Some(&alpha.id)).unwrap();
    s.assign_group("b", Some(&alpha.id)).unwrap();
    s.assign_group("c", Some(&beta.id)).unwrap();

    let groups = s.list_groups();
    assert_eq!(
        groups.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
        ["Alpha", "Beta"]
    );
    assert_eq!(groups[0].projects, ["https://github.com/acme/alpha"]);
    let members = s.group_members();
    assert_eq!(members[&alpha.id], ["a", "b"]);
    assert_eq!(members[&beta.id], ["c"]);
    assert_eq!(s.group_of("a").as_deref(), Some(alpha.id.as_str()));
    assert_eq!(s.group_of("c").as_deref(), Some(beta.id.as_str()));
    assert_eq!(s.group_of("d"), None, "no group.json: the default group");
}

#[test]
fn a_group_name_is_trimmed_limited_and_unique_ignoring_case() {
    let (_t, s) = store_with(&[]);
    let g = s.create_group("  Alpha  ", &[]).unwrap();
    assert_eq!(g.name, "Alpha");

    for bad in ["", "   ", &"x".repeat(MAX_GROUP_NAME + 1)] {
        assert!(
            matches!(
                s.create_group(bad, &[]),
                Err(GroupError::Invalid { field: "name", .. })
            ),
            "{bad:?}"
        );
    }
    assert!(
        s.create_group(&"é".repeat(MAX_GROUP_NAME), &[]).is_ok(),
        "characters, not bytes"
    );

    assert!(matches!(
        s.create_group("ALPHA", &[]),
        Err(GroupError::NameTaken(n)) if n == "ALPHA"
    ));
    let beta = s.create_group("Beta", &[]).unwrap();
    assert!(matches!(
        s.update_group(&beta.id, Some("alpha"), None),
        Err(GroupError::NameTaken(_))
    ));
    // Its own name, in another case, is a rename and not a clash.
    assert_eq!(
        s.update_group(&beta.id, Some("BETA"), None).unwrap().1.name,
        "BETA"
    );
    assert_eq!(s.list_groups().len(), 3);
}

// `projects` are normalized like `public_url`, so #806 compares them as strings.
#[test]
fn repository_urls_normalize_like_the_public_url_and_a_repeat_collapses() {
    for (raw, want) in [
        (
            "https://github.com/acme/alpha",
            "https://github.com/acme/alpha",
        ),
        (
            "  https://github.com/acme/alpha/ ",
            "https://github.com/acme/alpha",
        ),
        (
            "https://GitHub.com/acme/alpha.git",
            "https://github.com/acme/alpha",
        ),
        (
            "https://github.com/acme/alpha.git/",
            "https://github.com/acme/alpha",
        ),
        (
            "https://github.com/acme/alpha/.git",
            "https://github.com/acme/alpha",
        ),
    ] {
        assert_eq!(normalize_repo_url(raw).as_deref(), Ok(want), "{raw}");
    }
    // One normalization: whatever `normalize_public_url` refuses, a repository URL refuses too.
    for bad in [
        "",
        "github.com/acme/alpha",
        "http://github.com/acme/alpha",
        "git@github.com:acme/alpha.git",
        "https://user:pw@github.com/acme/alpha",
        "https://github.com/acme/alpha?x=1",
        "https://github.com/acme/alpha#readme",
        "https:///acme/alpha",
    ] {
        assert!(normalize_repo_url(bad).is_err(), "{bad:?} must be refused");
    }
    let one = normalize_projects(&urls(&[
        "https://github.com/acme/alpha",
        "https://github.com/acme/alpha.git",
        "https://github.com/acme/beta/",
    ]))
    .unwrap();
    assert_eq!(
        one,
        [
            "https://github.com/acme/alpha",
            "https://github.com/acme/beta"
        ]
    );
    let many: Vec<String> = (0..=MAX_PROJECTS)
        .map(|i| format!("https://github.com/acme/r{i}"))
        .collect();
    assert!(
        normalize_projects(&many).is_err(),
        "a group names at most {MAX_PROJECTS} repositories"
    );
}

#[test]
fn a_project_that_cannot_be_normalized_refuses_the_whole_group() {
    let (_t, s) = store_with(&[]);
    let e = s
        .create_group(
            "Alpha",
            &urls(&["https://github.com/acme/alpha", "http://nope"]),
        )
        .unwrap_err();
    assert!(
        matches!(
            e,
            GroupError::Invalid {
                field: "projects",
                ..
            }
        ),
        "{e:?}"
    );
    assert!(s.list_groups().is_empty(), "nothing was written");
}

#[test]
fn an_update_changes_only_what_it_names() {
    let (_t, s) = store_with(&[]);
    let g = s
        .create_group("Alpha", &urls(&["https://github.com/acme/alpha"]))
        .unwrap();
    let (_, renamed) = s.update_group(&g.id, Some("Gamma"), None).unwrap();
    assert_eq!(
        (renamed.name.as_str(), renamed.projects.len()),
        ("Gamma", 1)
    );
    let (before, cleared) = s.update_group(&g.id, None, Some(&[])).unwrap();
    assert_eq!(before.name, "Gamma");
    assert_eq!(
        (cleared.name.as_str(), cleared.projects.len()),
        ("Gamma", 0)
    );
    assert_eq!(cleared.created_at, g.created_at);
    assert!(matches!(
        s.update_group("nope", Some("x"), None),
        Err(GroupError::NotFound(id)) if id == "nope"
    ));
}

// The layout #805 to #807 build on: a key one of them adds is kept by a hostd that does not know it.
#[test]
fn a_group_file_keeps_keys_it_does_not_know_through_a_rename() {
    let (t, s) = store_with(&[]);
    let g = s.create_group("Alpha", &[]).unwrap();
    let path = t.path().join("groups").join(format!("{}.json", g.id));
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["max_agents"] = 2.into();
    v["a_future_key"] = serde_json::json!({"nested": [1, 2]});
    std::fs::write(&path, serde_json::to_vec_pretty(&v).unwrap()).unwrap();

    s.update_group(&g.id, Some("Renamed"), None).unwrap();

    let after: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(after["name"], "Renamed");
    assert_eq!(after["max_agents"], 2);
    assert_eq!(after["a_future_key"], serde_json::json!({"nested": [1, 2]}));
}

#[test]
fn a_group_file_is_the_documented_shape_and_private() {
    let (t, s) = store_with(&[]);
    let g = s
        .create_group("Alpha", &urls(&["https://github.com/acme/alpha"]))
        .unwrap();
    let path = t.path().join("groups").join(format!("{}.json", g.id));
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    keys.sort();
    assert_eq!(keys, ["created_at", "id", "name", "projects"]);
    assert_eq!(v["id"], g.id.as_str());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}

// Membership is the crewmate's own file, never a field of `crewmate.json` (a rolled-back hostd rewrites
// that file and drops what it does not know).
#[test]
fn membership_is_its_own_file_and_the_definition_has_no_group_field() {
    let (t, s) = store_with(&["a"]);
    let g = s.create_group("Alpha", &[]).unwrap();
    let definition = std::fs::read(t.path().join("crew/a/crewmate.json")).unwrap();

    s.assign_group("a", Some(&g.id)).unwrap();

    assert_eq!(
        std::fs::read(t.path().join("crew/a/crewmate.json")).unwrap(),
        definition,
        "crewmate.json is not touched"
    );
    let m: serde_json::Value =
        serde_json::from_slice(&std::fs::read(t.path().join("crew/a/group.json")).unwrap())
            .unwrap();
    assert_eq!(m, serde_json::json!({"group": g.id}));
    let def: serde_json::Value = serde_json::from_slice(&definition).unwrap();
    assert!(
        def.as_object()
            .unwrap()
            .keys()
            .all(|k| !k.contains("group"))
    );
    assert!(
        !std::fs::read_to_string(t.path().join("crew.json"))
            .unwrap_or_default()
            .contains("group")
    );
}

// Acceptance (#804): a rolled-back hostd leaves the group files and every member intact. Such a hostd
// loads and saves definitions and `crew.json` as this one does; it never reads `groups/` or `group.json`.
#[test]
fn a_hostd_that_rewrites_definitions_and_settings_leaves_groups_and_members_intact() {
    let (t, s) = store_with(&["a", "b", "c"]);
    let alpha = s
        .create_group("Alpha", &urls(&["https://github.com/acme/alpha"]))
        .unwrap();
    let beta = s.create_group("Beta", &[]).unwrap();
    s.assign_group("a", Some(&alpha.id)).unwrap();
    s.assign_group("b", Some(&beta.id)).unwrap();
    s.save_crew_settings(&CrewSettings {
        max_agents: 3,
        ..Default::default()
    })
    .unwrap();
    let snapshot = |root: &Path| {
        let mut out = std::collections::BTreeMap::new();
        for rel in [
            format!("groups/{}.json", alpha.id),
            format!("groups/{}.json", beta.id),
            "crew/a/group.json".to_string(),
            "crew/b/group.json".to_string(),
        ] {
            out.insert(rel.clone(), std::fs::read(root.join(rel)).unwrap());
        }
        out
    };
    let before = snapshot(t.path());

    // What the older hostd does on an update and on a settings change.
    for id in ["a", "b", "c"] {
        let c = s.load_crewmate(id).unwrap();
        s.save_crewmate(&c).unwrap();
    }
    let settings = s.load_crew_settings();
    s.save_crew_settings(&settings).unwrap();
    // And what it does when the owner deletes a crewmate it knows nothing about.
    s.delete_crewmate_dir("c").unwrap();

    assert_eq!(snapshot(t.path()), before);
    let members = s.group_members();
    assert_eq!(members[&alpha.id], ["a"]);
    assert_eq!(members[&beta.id], ["b"]);
    assert_eq!(s.list_groups().len(), 2);
}

#[test]
fn a_group_with_members_cannot_be_deleted_and_an_empty_one_can() {
    let (t, s) = store_with(&["a", "b"]);
    let g = s.create_group("Alpha", &[]).unwrap();
    s.assign_group("a", Some(&g.id)).unwrap();
    s.assign_group("b", Some(&g.id)).unwrap();

    assert!(matches!(
        s.delete_group(&g.id),
        Err(GroupError::NotEmpty(2))
    ));
    assert_eq!(s.list_groups().len(), 1, "still there");
    assert_eq!(
        s.group_of("a").as_deref(),
        Some(g.id.as_str()),
        "and so are its members"
    );

    s.assign_group("a", None).unwrap();
    s.assign_group("b", None).unwrap();
    assert!(
        !t.path().join("crew/a/group.json").exists(),
        "default group: no file"
    );
    s.delete_group(&g.id).unwrap();
    assert!(s.list_groups().is_empty());
    assert!(
        !t.path()
            .join("groups")
            .join(format!("{}.json", g.id))
            .exists()
    );
    assert!(matches!(
        s.delete_group(&g.id),
        Err(GroupError::NotFound(_))
    ));
}

// Deleting a crewmate takes its directory, and so its membership: no group names a crewmate that is gone.
#[test]
fn deleting_a_crewmate_empties_its_place_in_the_group() {
    let (_t, s) = store_with(&["a"]);
    let g = s.create_group("Alpha", &[]).unwrap();
    s.assign_group("a", Some(&g.id)).unwrap();
    s.delete_crewmate_dir("a").unwrap();
    assert!(s.group_members().get(&g.id).is_none_or(Vec::is_empty));
    s.delete_group(&g.id).unwrap();
}

// A move that lost the race against a delete left `crew/<id>/` with only `group.json`: it is no
// crewmate, so it is no member and the group can go.
#[test]
fn a_folder_with_only_a_membership_file_is_no_member() {
    let (t, s) = store_with(&["a"]);
    let g = s.create_group("Alpha", &[]).unwrap();
    s.assign_group("a", Some(&g.id)).unwrap();
    s.delete_crewmate_dir("a").unwrap();
    std::fs::create_dir_all(t.path().join("crew/a")).unwrap();
    std::fs::write(
        t.path().join("crew/a").join(super::groups::MEMBERSHIP),
        format!(r#"{{"group":"{}"}}"#, g.id),
    )
    .unwrap();
    assert!(!s.group_members().contains_key(&g.id));
    s.delete_group(&g.id).unwrap();
}

// A delete that lands first is never followed by a write into the directory it removed.
#[test]
fn assigning_a_deleted_crewmate_leaves_nothing_behind() {
    let (t, s) = store_with(&["a"]);
    let g = s.create_group("Alpha", &[]).unwrap();
    s.delete_crewmate_dir("a").unwrap();
    assert!(matches!(
        s.assign_group("a", Some(&g.id)),
        Err(GroupError::NoCrewmate(_))
    ));
    assert!(!t.path().join("crew/a").exists());
}

#[test]
fn assigning_to_a_missing_group_or_a_missing_crewmate_is_refused() {
    let (t, s) = store_with(&["a"]);
    let g = s.create_group("Alpha", &[]).unwrap();
    assert!(matches!(
        s.assign_group("a", Some("nope")),
        Err(GroupError::NotFound(_))
    ));
    assert!(!t.path().join("crew/a/group.json").exists());
    assert!(matches!(
        s.assign_group("ghost", Some(&g.id)),
        Err(GroupError::NoCrewmate(_))
    ));
    assert!(
        !t.path().join("crew/ghost").exists(),
        "no directory is made for it"
    );
    // A crewmate that was deleted by this process is refused too, never brought back as a directory.
    s.delete_crewmate_dir("a").unwrap();
    assert!(s.assign_group("a", Some(&g.id)).is_err());
    assert!(!t.path().join("crew/a").exists());
}

#[test]
fn moving_a_crewmate_between_groups_replaces_its_membership() {
    let (_t, s) = store_with(&["a"]);
    let (g1, g2) = (
        s.create_group("One", &[]).unwrap(),
        s.create_group("Two", &[]).unwrap(),
    );
    s.assign_group("a", Some(&g1.id)).unwrap();
    s.assign_group("a", Some(&g2.id)).unwrap();
    assert_eq!(s.group_of("a").as_deref(), Some(g2.id.as_str()));
    assert!(s.group_members().get(&g1.id).is_none_or(Vec::is_empty));
    s.assign_group("a", None).unwrap();
    s.assign_group("a", None).unwrap();
    assert_eq!(s.group_of("a"), None);
}

// A hand edit, a torn write or a restored backup: the rest still lists, the log says which file, and a
// member whose group cannot be read is in the default group, not lost.
#[test]
fn an_unreadable_group_file_is_skipped_and_its_members_read_as_default() {
    let (t, s) = store_with(&["a", "b"]);
    let good = s.create_group("Good", &[]).unwrap();
    let bad = s.create_group("Bad", &[]).unwrap();
    s.assign_group("a", Some(&good.id)).unwrap();
    s.assign_group("b", Some(&bad.id)).unwrap();
    std::fs::write(
        t.path().join("groups").join(format!("{}.json", bad.id)),
        b"{not json",
    )
    .unwrap();

    assert_eq!(
        s.list_groups()
            .iter()
            .map(|g| g.id.clone())
            .collect::<Vec<_>>(),
        std::slice::from_ref(&good.id)
    );
    assert_eq!(s.group_of("a").as_deref(), Some(good.id.as_str()));
    assert_eq!(s.group_of("b"), None);
    assert!(
        t.path().join("crew/b/group.json").exists(),
        "its membership file is left for when the group returns"
    );
}

#[test]
fn a_membership_that_is_not_json_reads_as_the_default_group() {
    let (t, s) = store_with(&["a"]);
    s.create_group("Alpha", &[]).unwrap();
    std::fs::write(t.path().join("crew/a/group.json"), b"").unwrap();
    assert_eq!(s.group_of("a"), None);
    assert!(s.group_members().values().all(Vec::is_empty));
}

// A file whose `id` is not its name is not this group: loading it would let a copy shadow another group.
#[test]
fn a_group_file_whose_id_is_not_its_name_is_skipped() {
    let (t, s) = store_with(&[]);
    let g = s.create_group("Alpha", &[]).unwrap();
    let path = t.path().join("groups").join(format!("{}.json", g.id));
    let copy = t.path().join("groups/copy.json");
    std::fs::copy(&path, &copy).unwrap();
    assert_eq!(s.list_groups().len(), 1);
    assert!(s.load_group("copy").is_err());
}

#[test]
fn a_group_id_that_is_not_a_plain_name_never_reaches_another_path() {
    let (t, s) = store_with(&["a"]);
    std::fs::write(t.path().join("victim.json"), "{}").unwrap();
    for id in ["../victim", "..", "a/b", "", "x.json", "ü"] {
        assert!(s.load_group(id).is_err(), "{id:?}");
        assert!(s.delete_group(id).is_err(), "{id:?}");
        assert!(s.assign_group("a", Some(id)).is_err(), "{id:?}");
        let g = Group {
            id: id.into(),
            name: "n".into(),
            projects: vec![],
            created_at: 1,
            max_agents: None,
            agent_memory_max: None,
            agent_cpu_max_pct: None,
            agent_io_read_bps_max: None,
            agent_io_write_bps_max: None,
            agent_heavy_hold_minutes: None,
            mission: None,
            extra: Default::default(),
        };
        assert!(s.save_group(&g).is_err(), "{id:?}");
    }
    assert!(t.path().join("victim.json").exists());
}

// Server-side ids are random like a crewmate's: two groups never share one.
#[test]
fn group_ids_are_fresh_plain_names() {
    let (_t, s) = store_with(&[]);
    let a = s.create_group("One", &[]).unwrap();
    let b = s.create_group("Two", &[]).unwrap();
    assert_ne!(a.id, b.id);
    for id in [&a.id, &b.id] {
        assert!(
            id.len() >= 16 && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'),
            "{id}"
        );
    }
}

use std::path::Path;

/// Every spelling of a member repository is inside; a look-alike is not.
#[test]
fn a_group_bounds_repositories_by_their_key() {
    let g: Group = serde_json::from_value(serde_json::json!({
        "id": "g", "name": "n", "created_at": 0,
        "projects": ["https://github.com/Acme/Alpha", "https://gitlab.com/Team/Repo"],
    }))
    .unwrap();
    for url in [
        "git@github.com:acme/alpha.git",
        "ssh://git@github.com/ACME/alpha",
        "git://github.com/acme/alpha.git",
        "git@gitlab.com:Team/Repo.git",
    ] {
        assert!(g.allows(url), "{url}");
    }
    for url in [
        "https://github.com/acme/alpha2",
        "https://gitlab.com/team/repo",
        "https://www.github.com/acme/alpha",
        "/srv/alpha",
    ] {
        assert!(!g.allows(url), "{url}");
    }
}
