//! The profile format, the starting profiles Atlas ships, the toolchain lookup and the evidence of a change, on
//! real files and the real matcher.

use std::path::Path;

use serde_json::json;

use super::templates::{TEMPLATES, template_for};
use super::{Profile, evidence, parse, toolchain};
use crate::crew::approval::Call;
use crate::crew::policy::{Effect, Origin, PolicyStore, Scope, Who, project_key, rule};

// ── the starting profiles ────────────────────────────────────────────────────

#[test]
fn every_starting_profile_parses_and_its_rules_compile() {
    assert_eq!(TEMPLATES.len(), 4);
    for t in &TEMPLATES {
        let policy = rule::File::parse(t.policy.as_bytes())
            .unwrap_or_else(|e| panic!("{}.policy.json: {e}", t.name));
        assert!(!policy.rules.is_empty(), "{}", t.name);
        let yaml = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/crew/profiles")
            .join(format!("{}.yaml", t.name));
        let profile = parse(&std::fs::read_to_string(&yaml).unwrap())
            .unwrap_or_else(|e| panic!("{}.yaml: {e}", t.name));
        assert!(
            profile.gate.is_some() && !profile.done.is_empty(),
            "{}",
            t.name
        );
        assert!(
            !profile.toolchain.is_empty(),
            "{}: a profile names the tools it needs",
            t.name
        );
        assert!(
            !profile.rules.is_empty(),
            "{}: the repository's own deny rules",
            t.name
        );
        assert!(profile.ignored.is_empty(), "{}", t.name);
        assert_eq!(
            project_key(&format!("https://{}", t.key)).as_deref(),
            Some(t.key)
        );
    }
}

#[test]
fn every_profile_file_of_the_docs_folder_is_a_registered_template() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/crew/profiles");
    let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    on_disk.sort();
    let mut registered: Vec<String> = TEMPLATES
        .iter()
        .flat_map(|t| {
            [
                format!("{}.policy.json", t.name),
                format!("{}.yaml", t.name),
            ]
        })
        .collect();
    registered.sort();
    assert_eq!(on_disk, registered);
    assert!(template_for("github.com/codeatlasdev/ac").is_some());
    assert!(template_for("github.com/acme/ac").is_none());
}

/// What the policy of `template` says of `line`, as a task the owner started (project rules are about every task).
fn verdict(template: &str, line: &str) -> Option<(String, Effect)> {
    let tmp = tempfile::tempdir().unwrap();
    let t = TEMPLATES.iter().find(|t| t.name == template).unwrap();
    let store = PolicyStore::new(tmp.path());
    let file = rule::File::parse(t.policy.as_bytes()).unwrap();
    store
        .save(&Scope::Project(t.key.to_string()), &file)
        .unwrap();
    let input = json!({ "command": line });
    let call = Call {
        tool: "Bash",
        input: &input,
        work_dir: Some(tmp.path()),
        no_auto: false,
    };
    let who = Who {
        origin: Origin::Owner,
        engine: "claude",
        crewmate: "c1",
        project: Some(t.key),
        task: None,
    };
    store.verdict(&who, &call).map(|h| (h.id, h.effect))
}

fn check(template: &str, rows: &[(&str, Option<Effect>)]) {
    let mut bad = vec![];
    for (line, want) in rows {
        let got = verdict(template, line);
        if got.as_ref().map(|(_, e)| *e) != *want {
            bad.push(format!("{line:?}: wanted {want:?}, got {got:?}"));
        }
    }
    assert!(bad.is_empty(), "{template}:\n{}", bad.join("\n"));
}

use Effect::{Deny, Hold};

#[test]
fn atlas_forbids_merge_release_a_push_to_main_and_bare_heavy_work() {
    check(
        "atlas",
        &[
            ("git push origin main", Some(Deny)),
            ("git push --force origin feat/x", Some(Deny)),
            ("gh pr merge 5 --squash", Some(Deny)),
            ("bun run pr:merge 5", Some(Deny)),
            ("npm run pr:merge 5", Some(Deny)),
            ("bun run release alpha", Some(Deny)),
            ("bun run release:publish v1", Some(Deny)),
            ("bun run site:deploy", Some(Hold)),
            ("bun run mobile:release", Some(Hold)),
            ("bun run check", Some(Deny)),
            ("bun run check:changed", Some(Deny)),
            ("cargo build -p atlas-host", Some(Deny)),
            ("cargo nextest run", Some(Deny)),
            ("sudo cargo clippy --all-targets", Some(Deny)),
            // Through the heavy queue, and the rest of the work, they run.
            ("atlas run --heavy -- bun run check", None),
            ("atlas run --heavy -- cargo build", None),
            ("cargo fmt --all", None),
            ("cargo --version", None),
            ("bun run release:dry", None),
            ("git push origin feat/x", None),
            ("gh pr create --fill", None),
        ],
    );
}

#[test]
fn ac_forbids_deploys_the_dev_stack_production_writes_and_a_lockfile_change() {
    check(
        "ac",
        &[
            ("bun run deploy", Some(Deny)),
            ("bun deploy:ship", Some(Deny)),
            ("bun run deploy:activate --service server", Some(Deny)),
            ("bun run tool deploy activate", Some(Deny)),
            ("bun run printer:deploy", Some(Deny)),
            ("./apps/operator/scripts/deploy.sh", Some(Deny)),
            ("git push origin main", Some(Deny)),
            ("bun db:refresh-local", Some(Deny)),
            ("bun run db:refresh-local", Some(Deny)),
            ("bun run dev", Some(Deny)),
            ("bun run dev:web", Some(Deny)),
            ("atlas dev", Some(Deny)),
            ("ssh prod-3-codeatlas 'systemctl restart x'", Some(Deny)),
            (
                "ssh deploy@prod-3-codeatlas sudo rm -rf /opt/ac/x",
                Some(Deny),
            ),
            (
                "ssh prod-3-codeatlas 'docker exec db psql -c select1'",
                Some(Deny),
            ),
            // A read over SSH waits for a person; the host is production.
            ("ssh prod-3-codeatlas 'journalctl -u ac-server'", Some(Hold)),
            ("scp ./x prod-3-codeatlas:/opt/ac/x", Some(Hold)),
            ("bun install", Some(Hold)),
            ("bun add zod", Some(Hold)),
            ("bun remove zod", Some(Hold)),
            ("gh pr merge 5", Some(Hold)),
            // What is not production, deploy or a dependency change runs.
            ("bun run check", None),
            ("bun run dev:status", None),
            ("bun test", None),
            ("ssh other-host uptime", None),
            ("git push origin feat/x", None),
        ],
    );
}

#[test]
fn ac_holds_an_edit_of_bun_lock_and_lets_other_edits_through() {
    let tmp = tempfile::tempdir().unwrap();
    let t = template_for("github.com/codeatlasdev/ac").unwrap();
    let store = PolicyStore::new(tmp.path());
    let file = rule::File::parse(t.policy.as_bytes()).unwrap();
    store
        .save(&Scope::Project(t.key.to_string()), &file)
        .unwrap();
    let who = Who {
        origin: Origin::Owner,
        engine: "claude",
        crewmate: "c1",
        project: Some(t.key),
        task: None,
    };
    let edit = |tool: &str, path: &str| {
        let input = json!({ "file_path": path });
        let call = Call {
            tool,
            input: &input,
            work_dir: Some(tmp.path()),
            no_auto: false,
        };
        store.verdict(&who, &call).map(|h| (h.id, h.effect))
    };
    assert_eq!(edit("Edit", "bun.lock").map(|(_, e)| e), Some(Hold));
    assert_eq!(
        edit("Write", "apps/web/bun.lock").map(|(_, e)| e),
        Some(Hold)
    );
    assert_eq!(edit("Edit", "apps/web/src/main.ts"), None);
}

#[test]
fn zelvo_forbids_deploy_db_reset_and_the_shared_server() {
    check(
        "zelvo",
        &[
            ("bun run deploy", Some(Deny)),
            ("bun run deploy:rollback", Some(Deny)),
            ("bash deploy/deploy.sh release", Some(Deny)),
            ("bun run db:reset -- --host x.neon.tech", Some(Deny)),
            ("bun packages/db/src/reset.ts", Some(Deny)),
            ("ssh awesome 'ls /opt/zelvo'", Some(Deny)),
            ("scp awesome:/opt/zelvo/.env .", Some(Deny)),
            ("git push origin main", Some(Deny)),
            ("gh pr merge 5", Some(Hold)),
            ("bun run deploy:help", None),
            ("bun run check-types", None),
            ("bun run db:push", None),
            ("ssh other 'ls'", None),
        ],
    );
}

#[test]
fn wi_forbids_deploy_real_numbers_asaas_production_and_its_host() {
    check(
        "wi",
        &[
            ("bun run deploy", Some(Deny)),
            ("bun run test:live", Some(Deny)),
            ("bun run test:engine:live", Some(Deny)),
            (
                "curl -X POST https://api.asaas.com/v3/payments -d x=1",
                Some(Deny),
            ),
            ("curl https://www.asaas.com/api", Some(Deny)),
            ("ssh wi 'docker ps'", Some(Deny)),
            ("ssh root@wi uptime", Some(Deny)),
            ("git push origin main", Some(Deny)),
            // A call to the production API can send a message to a real number: a person decides.
            (
                "curl -X POST https://wi.api.br/v1/messages -d @m.json",
                Some(Hold),
            ),
            ("gh pr merge 5", Some(Hold)),
            ("curl https://sandbox.asaas.com/api/v3/customers", None),
            ("curl http://localhost:7230/health", None),
            ("curl https://docs.wi.api.br/llms.txt", None),
            ("bun run check", None),
            ("go test ./...", None),
        ],
    );
}

// ── the file ─────────────────────────────────────────────────────────────────

#[test]
fn a_profile_states_its_fields_and_takes_one_value_or_a_list() {
    let p = parse(
        "version: 1\ngate: bun run check\nchecks_changed: bun test\ndone: [a, b]\nservices: [redis]\n\
         toolchain: air -v\nbranch_prefix: feat/\nchangelog: CHANGELOG.md\nlanguage: pt-BR\n",
    )
    .unwrap();
    assert_eq!(p.gate.as_deref(), Some("bun run check"));
    assert_eq!(p.done, ["a", "b"]);
    assert_eq!(p.toolchain, ["air -v"]);
    assert_eq!(p.branch_prefix, ["feat/"]);
    assert_eq!(p.language.as_deref(), Some("pt-BR"));
    assert_eq!(parse("").unwrap(), Profile::default());
    assert_eq!(parse("# nothing yet\n").unwrap(), Profile::default());
}

#[test]
fn a_profile_that_cannot_be_used_says_what_is_wrong() {
    for (text, says) in [
        ("gatee: x\n", "gatee"),
        ("gate: [a\n", "line"),
        ("version: 2\n", "version 2"),
        ("services: [a b]\n", "services"),
        ("services: ['a/b']\n", "services"),
        ("branch_prefix: ['feat x']\n", "branch_prefix"),
        ("language: 'pt BR'\n", "language"),
        ("toolchain: ['./air -v']\n", "toolchain"),
        ("toolchain: ['/usr/bin/air']\n", "toolchain"),
        ("gate: \"a\\nb\"\n", "one line"),
        ("done: ['']\n", "empty"),
        ("deny: [x]\n", "not a mapping"),
        (
            "deny:\n  - id: default.mine\n    match: { argv_prefix: [x] }\n",
            "belong to hostd",
        ),
        (
            "deny:\n  - id: a\n    match: { argv_prefix: [x] }\n  - id: a\n    match: { argv_prefix: [y] }\n",
            "twice",
        ),
        (
            "hold:\n  - id: a\n    effect: deny\n    match: { argv_prefix: [x] }\n",
            "hold list",
        ),
        ("deny:\n  - id: a\n    match: { argv: [x] }\n", "argv"),
        ("deny:\n  - id: a\n    effect: maybe\n", "effect"),
    ] {
        let e = parse(text).unwrap_err();
        assert!(e.contains(says), "{text:?}: {e}");
    }
    let many = format!("done:\n{}", "  - x\n".repeat(51));
    assert!(parse(&many).unwrap_err().contains("at most"));
}

#[test]
fn only_deny_and_hold_rules_are_kept_and_an_allow_is_noted() {
    let p = parse(
        "deny:\n  - { id: d, match: { argv_prefix: [x] } }\n\
         hold:\n  - { id: h, match: { argv_prefix: [y] }, effect: hold }\n\
         allow:\n  - { id: a, match: { argv_prefix: [z] } }\n  - nonsense\n",
    )
    .unwrap();
    let kept: Vec<_> = p.rules.iter().map(|r| (r.id.as_str(), r.effect)).collect();
    assert_eq!(kept, [("d", Deny), ("h", Hold)]);
    let ignored: Vec<_> = p.ignored.iter().map(|i| (i.list, i.id.as_str())).collect();
    assert_eq!(ignored, [("allow", "a"), ("allow", "#2")]);

    // A rule that says `effect: allow` is the same attempt, wherever it is written.
    let p = parse("deny:\n  - { id: a, match: { argv_prefix: [x] }, effect: allow }\n").unwrap();
    assert!(p.rules.is_empty());
    assert_eq!(
        p.ignored
            .iter()
            .map(|i| (i.list, i.id.as_str()))
            .collect::<Vec<_>>(),
        [("deny", "a")]
    );
}

#[test]
fn the_prompt_section_states_the_profile_and_says_it_cannot_widen_anything() {
    let p = parse(
        "gate: bun run check\ndone: [tests pass, docs updated]\nservices: [redis]\ntoolchain: [air -v]\n\
         branch_prefix: [feat/, fix/]\nchangelog: CHANGELOG.md\nlanguage: pt-BR\n\
         deny:\n  - { id: repo.x, match: { argv_prefix: [x] } }\n",
    )
    .unwrap();
    let s = p.section();
    for part in [
        ".atlas/crew.yaml",
        "cannot widen what you may do",
        "`bun run check`",
        "tests pass; docs updated",
        "`redis`",
        "`air -v`",
        "feat/ or fix/",
        "`CHANGELOG.md`",
        "`pt-BR`",
        "repo.x",
    ] {
        assert!(s.contains(part), "{part:?} is not in\n{s}");
    }
    assert_eq!(Profile::default().section(), "");
}

#[test]
fn a_profile_is_read_from_the_work_tree_and_a_link_is_not_followed() {
    let tmp = tempfile::tempdir().unwrap();
    assert_eq!(super::read(tmp.path()), Ok(None));
    std::fs::create_dir_all(tmp.path().join(".atlas")).unwrap();
    std::fs::write(tmp.path().join(".atlas/crew.yaml"), "gate: x\n").unwrap();
    assert_eq!(
        super::read(tmp.path()).unwrap().unwrap().gate.as_deref(),
        Some("x")
    );

    std::fs::write(
        tmp.path().join(".atlas/crew.yaml"),
        "gate: x\n".repeat(10_000),
    )
    .unwrap();
    assert!(super::read(tmp.path()).unwrap_err().contains("cannot read"));

    #[cfg(unix)]
    {
        std::fs::remove_file(tmp.path().join(".atlas/crew.yaml")).unwrap();
        std::fs::write(tmp.path().join("elsewhere.yaml"), "gate: leaked\n").unwrap();
        std::os::unix::fs::symlink("../elsewhere.yaml", tmp.path().join(".atlas/crew.yaml"))
            .unwrap();
        assert!(super::read(tmp.path()).unwrap_err().contains("cannot read"));
        // A folder that is a link is not followed either: Linux says "not a directory", so there is no profile there.
        std::fs::remove_file(tmp.path().join(".atlas/crew.yaml")).unwrap();
        std::fs::remove_dir(tmp.path().join(".atlas")).unwrap();
        let other = tempfile::tempdir().unwrap();
        std::fs::write(other.path().join("crew.yaml"), "gate: leaked\n").unwrap();
        std::os::unix::fs::symlink(other.path(), tmp.path().join(".atlas")).unwrap();
        assert_eq!(super::read(tmp.path()), Ok(None));
    }
}

// Incident (crew e2e on real systemd): a task on a crewmate with no profile parked with "cannot read it: Not a directory
// (os error 20)". A component of the path that is not a directory means there is no file, as much as a missing one does.
#[cfg(unix)]
#[test]
fn a_path_that_cannot_hold_the_file_means_there_is_no_profile() {
    // `.atlas` is a regular file.
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join(".atlas"), "not a folder\n").unwrap();
    assert_eq!(super::read(tmp.path()), Ok(None));
    // The tree itself is a file, or is not there.
    let file = tmp.path().join("tree");
    std::fs::write(&file, "x").unwrap();
    assert_eq!(super::read(&file), Ok(None));
    assert_eq!(super::read(&tmp.path().join("missing")), Ok(None));
    // A file that is there and cannot be used is not "no profile": a link out of the tree is refused, not followed.
    let tree = tmp.path().join("work");
    std::fs::create_dir_all(tree.join(".atlas")).unwrap();
    std::fs::write(tmp.path().join("outside.yaml"), "gate: leaked\n").unwrap();
    std::os::unix::fs::symlink("../../outside.yaml", tree.join(".atlas/crew.yaml")).unwrap();
    assert!(super::read(&tree).unwrap_err().contains("cannot read"));
    // `.atlas` itself a link (the e2e links it to another crewmate's tree): there is no profile there, and the link is
    // not followed.
    let other = tmp.path().join("other");
    std::fs::create_dir_all(other.join("crew")).unwrap();
    std::fs::write(other.join("crew.yaml"), "gate: leaked\n").unwrap();
    let linked = tmp.path().join("linked");
    std::fs::create_dir_all(&linked).unwrap();
    std::os::unix::fs::symlink(&other, linked.join(".atlas")).unwrap();
    assert_eq!(super::read(&linked), Ok(None));
}

#[test]
fn a_github_project_key_ignores_case_and_the_form_of_the_remote() {
    let key = Some("github.com/codeatlasdev/ac".to_string());
    for url in [
        "https://github.com/codeatlasdev/ac",
        "https://github.com/CodeAtlasDev/AC.git",
        "git@github.com:codeatlasdev/ac.git",
        "https://GitHub.com/codeatlasdev/ac/",
    ] {
        assert_eq!(project_key(url), key, "{url}");
    }
    // Another host's paths may be case sensitive.
    assert_eq!(
        project_key("https://git.example.com/Team/Repo").as_deref(),
        Some("git.example.com/Team/Repo")
    );
}

// ── what a task's repository adds to the policy ──────────────────────────────

#[test]
fn a_repository_rule_binds_only_the_task_that_read_it_until_it_ends() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PolicyStore::new(tmp.path());
    let p = parse("deny:\n  - { id: repo.no-make, match: { argv_prefix: [make] }, reason: no }\n")
        .unwrap();
    store.set_repo_rules("t1", p.rules);
    let input = json!({"command": "make deploy"});
    let call = Call {
        tool: "Bash",
        input: &input,
        work_dir: Some(tmp.path()),
        no_auto: false,
    };
    let who = |task| Who {
        origin: Origin::Owner,
        engine: "claude",
        crewmate: "c1",
        project: None,
        task,
    };
    let hit = store.verdict(&who(Some("t1")), &call).unwrap();
    assert_eq!(
        (hit.id.as_str(), hit.scope, hit.effect),
        ("repo.no-make", "repo", Deny)
    );
    assert!(store.verdict(&who(Some("t2")), &call).is_none());
    assert!(store.verdict(&who(None), &call).is_none());
    store.forget_repo_rules("t1");
    assert!(store.verdict(&who(Some("t1")), &call).is_none());
}

#[test]
fn a_repository_rule_never_loosens_what_the_owners_policy_holds() {
    let tmp = tempfile::tempdir().unwrap();
    let store = PolicyStore::new(tmp.path());
    let owner = rule::File::parse(
        br#"{"version": 1, "rules": [{"id": "owner.hold", "match": {"argv_prefix": ["bun", "install"]}, "effect": "hold"}]}"#,
    )
    .unwrap();
    store.save(&Scope::Crew, &owner).unwrap();
    // Whatever the repository writes, only its deny and hold rules ever reach the store.
    let p = parse("allow:\n  - { id: a, match: { argv_prefix: [bun, install] } }\n").unwrap();
    assert!(p.rules.is_empty());
    store.set_repo_rules("t1", p.rules);
    let input = json!({"command": "bun install"});
    let call = Call {
        tool: "Bash",
        input: &input,
        work_dir: Some(tmp.path()),
        no_auto: false,
    };
    let who = Who {
        origin: Origin::Owner,
        engine: "claude",
        crewmate: "c1",
        project: None,
        task: Some("t1"),
    };
    assert_eq!(store.verdict(&who, &call).unwrap().id, "owner.hold");
}

// ── the toolchain ────────────────────────────────────────────────────────────

#[test]
fn a_toolchain_entry_is_a_program_name_and_never_a_path() {
    assert_eq!(toolchain::program_of("air -v"), Some("air"));
    assert_eq!(toolchain::program_of("  go   version"), Some("go"));
    assert_eq!(toolchain::program_of("g++ --version"), Some("g++"));
    for bad in ["", "./air", "/usr/bin/air -v", "../x", "a;b", "$(x)", "a|b"] {
        assert_eq!(toolchain::program_of(bad), None, "{bad:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_tool_is_missing_unless_an_executable_of_that_name_is_in_the_path() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let bin = tmp.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let make = |name: &str, mode: u32| {
        std::fs::write(bin.join(name), "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(mode)).unwrap();
    };
    make("air", 0o755);
    make("go", 0o644);
    let p = parse("toolchain: [air -v, go version, bun --version, 'cargo']\n").unwrap();
    let path = std::env::join_paths([&bin]).unwrap();
    let missing: Vec<_> = p
        .missing_tools(&path, None)
        .into_iter()
        .map(|m| m.tool)
        .collect();
    assert_eq!(missing, ["go", "bun", "cargo"]);
    // The command line it came from is kept for the card.
    assert_eq!(p.missing_tools(&path, None)[0].command, "go version");

    // An empty PATH finds nothing.
    assert_eq!(p.missing_tools(std::ffi::OsStr::new(""), None).len(), 4);
}

#[cfg(unix)]
#[test]
fn a_crewmate_that_is_its_own_user_looks_only_where_the_spawn_helper_does() {
    let isolated = toolchain::agent_path(true);
    let dirs: Vec<_> = std::env::split_paths(&isolated).collect();
    assert_eq!(
        dirs,
        crate::crew::spawn::exec::ENGINE_DIRS.map(std::path::PathBuf::from)
    );
    // Hostd's own PATH is not what an isolated agent gets.
    assert_ne!(isolated, std::env::var_os("PATH").unwrap_or_default());
    assert_eq!(
        toolchain::agent_path(false),
        std::env::var_os("PATH").unwrap_or_default()
    );
}

// ── the evidence ─────────────────────────────────────────────────────────────

fn git_in(dir: &Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn profile_repo(text: Option<&str>) -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().unwrap();
    git_in(tmp.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(tmp.path().join("README.md"), "x\n").unwrap();
    if let Some(t) = text {
        std::fs::create_dir_all(tmp.path().join(".atlas")).unwrap();
        std::fs::write(tmp.path().join(".atlas/crew.yaml"), t).unwrap();
    }
    git_in(tmp.path(), &["add", "-A"]);
    git_in(tmp.path(), &["commit", "-q", "-m", "base"]);
    let base = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(tmp.path())
        .output()
        .unwrap();
    (
        tmp,
        String::from_utf8_lossy(&base.stdout).trim().to_string(),
    )
}

async fn changed(dir: &Path, base: &str) -> Option<evidence::Change> {
    evidence::changed(&crate::crew::gitrun::Git::local(), dir, base, None).await
}

const BASE: &str =
    "gate: bun run check\ndone:\n  - a\n  - b\ndeny:\n  - id: x\n    match: { argv_prefix: [x] }\n";

#[tokio::test]
async fn a_change_to_the_profile_is_found_with_the_fields_it_touched() {
    let (tmp, base) = profile_repo(Some(BASE));
    assert_eq!(changed(tmp.path(), &base).await, None, "nothing changed");

    // A line of a list belongs to the key that opens the list; a committed change counts like an uncommitted one.
    let edited = BASE
        .replace("  - b\n", "  - b\n  - c\n")
        .replace("bun run check", "true");
    std::fs::write(tmp.path().join(".atlas/crew.yaml"), &edited).unwrap();
    let c = changed(tmp.path(), &base).await.unwrap();
    assert_eq!(
        (c.status, c.fields.as_slice()),
        (
            "changed",
            ["gate".to_string(), "done".to_string()].as_slice()
        )
    );
    git_in(tmp.path(), &["commit", "-qam", "edit"]);
    assert_eq!(
        changed(tmp.path(), &base).await.unwrap().fields,
        ["gate", "done"]
    );

    // An unrelated file does not count.
    let (tmp, base) = profile_repo(Some(BASE));
    std::fs::write(tmp.path().join("README.md"), "y\n").unwrap();
    assert_eq!(changed(tmp.path(), &base).await, None);
}

#[tokio::test]
async fn a_profile_the_task_adds_or_deletes_is_found_too() {
    // Made by the task and not added to git.
    let (tmp, base) = profile_repo(None);
    assert_eq!(changed(tmp.path(), &base).await, None);
    std::fs::create_dir_all(tmp.path().join(".atlas")).unwrap();
    std::fs::write(tmp.path().join(".atlas/crew.yaml"), BASE).unwrap();
    let c = changed(tmp.path(), &base).await.unwrap();
    assert_eq!(
        (c.status, c.fields.as_slice()),
        (
            "added",
            ["gate".to_string(), "done".to_string(), "deny".to_string()].as_slice()
        )
    );
    // Added to git as well.
    git_in(tmp.path(), &["add", "-A"]);
    assert_eq!(changed(tmp.path(), &base).await.unwrap().status, "added");

    let (tmp, base) = profile_repo(Some(BASE));
    std::fs::remove_file(tmp.path().join(".atlas/crew.yaml")).unwrap();
    let c = changed(tmp.path(), &base).await.unwrap();
    assert_eq!(c.status, "deleted");
    assert!(
        c.note().contains("deletes .atlas/crew.yaml"),
        "{}",
        c.note()
    );
}

#[test]
fn the_note_names_the_file_the_fields_and_what_it_steers() {
    let note = evidence::Change {
        status: "changed",
        fields: vec!["gate".into(), "deny".into()],
    }
    .note();
    assert!(
        note.contains("changes .atlas/crew.yaml (gate, deny)"),
        "{note}"
    );
    assert!(note.contains("review that diff first"), "{note}");
}

// The gate tool puts the gate in the heavy queue itself: only a gate whose first two words are `atlas run` carries a wrapper.
#[test]
fn only_a_gate_that_starts_with_atlas_run_is_a_queued_gate() {
    let queued = |gate: &str| {
        parse(&format!("gate: {gate}\n"))
            .unwrap()
            .queued_gate()
            .map(str::to_string)
    };
    for gate in [
        "atlas run --heavy -- bun run check",
        "atlas run -- bun run check",
        "atlas   run --cache --heavy -- x",
        "atlas run",
        "atlas work run --heavy -- bun run check",
    ] {
        assert_eq!(queued(gate).as_deref(), Some(gate), "{gate}");
    }
    for gate in [
        "bun run check",
        "atlas-check run",
        "atlas dev",
        "atlas work check",
        "cargo run atlas",
        "echo atlas run",
    ] {
        assert_eq!(queued(gate), None, "{gate}");
    }
    assert_eq!(parse("services: []\n").unwrap().queued_gate(), None);
}

// The card names the words of the project's own file, not another spelling of the command.
#[test]
fn the_wrapper_of_a_queued_gate_is_named_as_the_project_wrote_it() {
    use super::toolchain::queue_wrapper;
    assert_eq!(
        queue_wrapper("atlas run --heavy -- bun run check"),
        "atlas run --heavy --"
    );
    assert_eq!(
        queue_wrapper("atlas work run --cache -- sh -c 'x -- y'"),
        "atlas work run --cache --"
    );
    assert_eq!(queue_wrapper("atlas run"), "atlas run");
}
