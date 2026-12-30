//! The guard, changes to the checks, commands that resolve a conflict, and `--list`.

use super::*;

/// An agent's session that the maintainer granted `action`.
fn granted(action: &'static str) -> [(&'static str, &'static str); 2] {
    [("CLAUDECODE", "1"), (crate::guard::OVERRIDE_ENV, action)]
}

#[test]
fn only_an_agent_at_the_strict_level_without_the_grant_is_held_from_merging() {
    let lands = |w: &World, caller: &[(&str, &str)]| {
        w.pr(1, "a", &[("a.txt", "x")]);
        let r = w.land_with(&["a"], caller, false);
        (r.changes[0].status, r.changes[0].code)
    };
    let held = (Status::Ready, Some("land.no_grant"));
    let landed = (Status::Landed, None);
    assert_eq!(lands(&strict("merge", "true\n"), AGENT), held);
    assert_eq!(lands(&strict("merge", "true\n"), &[]), landed, "a person");
    assert_eq!(
        lands(&world("merge", "true\n"), AGENT),
        landed,
        "the default level"
    );
    assert_eq!(
        lands(&strict("merge", "true\n"), &granted("merge")),
        landed,
        "a granted session"
    );
    let machine = strict("merge", "true\n");
    let config = format!(
        "[atlas]\n\t{} = merge\n",
        crate::guard::GRANT_KEY.trim_start_matches("atlas.")
    );
    std::fs::write(machine.tmp.path().join("gitconfig"), config).unwrap();
    assert_eq!(lands(&machine, AGENT), landed, "a granted machine");
}

#[test]
fn pushing_to_a_protected_base_at_the_strict_level_needs_the_push_grant() {
    let w = strict("push", "true\n");
    w.branch("a", &[("a.txt", "x")]);
    let r = w.land_with(&["a"], AGENT, false);
    assert_eq!(statuses(&r), [("a", Status::Ready)], "{r:?}");
    assert_eq!(r.changes[0].next.as_deref(), Some("atlas work land a"));
    assert!(!w.on_main("a.txt"));
    assert_eq!(
        statuses(&w.land_with(&["a"], &granted("push"), false)),
        [("a", Status::Landed)]
    );
}

#[test]
fn a_change_to_how_it_is_checked_says_so_and_no_grant_merges_it() {
    let w = strict("merge", "true\n");
    let yaml = w.read("repo/atlas.yaml").replace("sh check.sh", "true");
    w.pr(1, "a", &[("atlas.yaml", &yaml)]);
    let r = w.land_with(&["a"], &granted("merge"), false);
    assert_eq!(r.changes[0].edits_checks, ["atlas.yaml"], "{r:?}");
    assert_eq!(r.changes[0].code, Some("land.edits_checks"));
    assert!(w.read("gh/merged").is_empty());
    let person = w.land(&["a"]);
    assert_eq!(statuses(&person), [("a", Status::Landed)]);
    assert_eq!(person.changes[0].edits_checks, ["atlas.yaml"]);
}

#[test]
fn a_file_the_check_command_names_is_part_of_how_it_is_checked() {
    let w = World::new("affected:\n  command: 'sh ./plan.sh'\nland:\n  how: push\n");
    let plan = "cat >/dev/null; echo '{\"checks\":[{\"id\":\"a\",\"run\":\"true\"}]}'\n";
    w.write("plan.sh", plan);
    w.commit("plan");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    w.branch("a", &[("plan.sh", &format!("# looser\n{plan}"))]);
    w.branch("b", &[("b.txt", "x")]);
    let r = w.land(&["a", "b"]);
    assert!(r.ok, "{r:?}");
    assert_eq!(r.changes[0].edits_checks, ["plan.sh"]);
    assert!(r.changes[1].edits_checks.is_empty());
}

/// Two branches that each rewrite the `source_sha` line of one page; `fix` is the command for its conflicts.
fn pages(fix: &str) -> World {
    let page = |sha: &str, body: &str| format!("source_sha: {sha}\n\none\ntwo\nthree\n{body}\n");
    let w = World::new(
        "affected:\n  checks:\n    - { id: unit, run: 'true', match: ['**'] }\nland:\n  how: push\n  generated: { 'pt/*.md': 'sh fix.sh' }\n",
    );
    w.write("fix.sh", fix);
    w.write("pt/a.md", &page("0", "end"));
    w.commit("page");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    w.branch("a", &[("pt/a.md", &page("1", "end"))]);
    w.branch("b", &[("pt/a.md", &page("2", "other end"))]);
    w
}

#[test]
fn a_command_resolves_a_conflict_inside_a_file_and_keeps_the_rest() {
    let w = pages(
        "test -z \"$ATLAS_LAND_FILE\" && exit 0\nawk '/^<<<<<<< /{print \"source_sha: 3\"; skip=1; next} /^>>>>>>> /{skip=0; next} !skip' \"$ATLAS_LAND_FILE\" > out && mv out \"$ATLAS_LAND_FILE\"\n",
    );
    let r = w.land(&["a", "b"]);
    assert!(r.ok, "{r:?}");
    assert_eq!(
        w.origin(&["show", "main:pt/a.md"]),
        "source_sha: 3\n\none\ntwo\nthree\nother end"
    );
}

#[test]
fn a_marker_left_by_the_command_is_a_conflict() {
    let w = pages("true\n");
    let r = w.land(&["a", "b"]);
    assert_eq!(
        statuses(&r),
        [("a", Status::Landed), ("b", Status::Stopped)],
        "{r:?}"
    );
    assert_eq!(r.changes[1].code, Some("land.conflict"));
    assert_eq!(r.changes[1].files, ["pt/a.md"]);
    assert!(!w.origin(&["show", "main:pt/a.md"]).contains("<<<<<<<"));
}

#[tokio::test]
async fn list_asks_github_once_and_shows_live_worktrees_and_open_pull_requests() {
    let w = world("push", "true\n");
    for name in ["ahead", "clash", "shelved", "squashed", "remote-pr"] {
        let file = if name == "clash" { "shared.txt" } else { name };
        w.branch(name, &[(file, "x\n")]);
    }
    for name in ["ahead", "clash", "squashed"] {
        let dir = w.tmp.path().join(format!("wt-{name}"));
        sh(
            &w.repo,
            &["worktree", "add", "-q", &dir.to_string_lossy(), name],
        );
    }
    sh(&w.repo, &["push", "-q", "origin", "remote-pr", "squashed"]);
    sh(&w.repo, &["branch", "-q", "-D", "remote-pr"]);
    w.gh("pr/7", "remote-pr OPEN false\n");
    w.gh("pr/8", "squashed MERGED false\n");
    w.write("shared.txt", "main\n");
    w.commit("main moves");
    sh(&w.repo, &["push", "-q", "origin", "main"]);
    let env = [
        (
            "PATH".to_string(),
            format!(
                "{}:{}",
                w.tmp.path().join("bin").display(),
                std::env::var("PATH").unwrap()
            ),
        ),
        (
            "GH".to_string(),
            w.tmp.path().join("gh").display().to_string(),
        ),
    ];
    let q = list(&w.repo, &env).await;
    assert!(q.ok, "{q:?}");
    let why: Vec<(&str, &str, Option<u64>)> = q
        .waiting
        .iter()
        .map(|x| (x.branch.as_str(), x.why, x.pr))
        .collect();
    assert_eq!(
        why,
        [
            ("ahead", "behind", None),
            ("clash", "conflict", None),
            ("remote-pr", "behind", Some(7))
        ]
    );
    assert_eq!(w.read("gh/listed").lines().count(), 1);
}
