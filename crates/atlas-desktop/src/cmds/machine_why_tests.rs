use super::*;
use atlas_core::hygiene::Owner as Starter;
use atlas_core::machine::{Facts, why::Total};

fn root(session: &str, kind: Kind, pid: u32, label: &str) -> Root {
    Root {
        session: session.into(),
        owner: Starter { pid: 1, start: 1 },
        pid,
        start: 1,
        kind,
        label: label.into(),
        project: Some("/w/shop".into()),
        started_at: 0,
    }
}

fn group(session: Option<&str>, name: &str, suspected: bool) -> Group {
    Group {
        session: session.map(Into::into),
        atlas: false,
        name: name.into(),
        pid: None,
        project: Some("shop".into()),
        suspected,
        processes: 1,
        cpu: 50.0,
        mem: 3 << 30,
        runs: Vec::new(),
    }
}

// Regenerate with `UPDATE_FIXTURES=1`: the desktop's view tests read this report.
#[test]
fn stop_is_offered_only_for_what_atlas_started_and_the_view_reads_this_report() {
    let roots = [
        root("t", Kind::Terminal, 10, "omp"),
        root("r:web", Kind::Service, 20, "web"),
        root("b", Kind::Browser, 30, "chrome"),
    ];
    let why = machine::Why {
        facts: Facts {
            at: 0,
            cores: 8,
            load: None,
            mem_available_pct: Some(4),
            mem_total_bytes: Some(16 << 30),
            pressure: None,
            swap_used_bytes: None,
            disk: None,
        },
        total: Total::default(),
        groups: vec![
            group(Some("t"), "omp", false),
            group(Some("r:web"), "web", false),
            group(Some("b"), "chrome", false),
            group(Some("t"), "guessed", true),
            group(None, "Xcode", false),
            Group {
                atlas: true,
                project: None,
                ..group(None, "Atlas", false)
            },
        ],
        outside_queue: Vec::new(),
    };
    let ptys = [("pty-1".to_string(), 10)];
    let projects = [("p1".to_string(), "/w/shop".to_string())];
    let got = report(why, &roots, &ptys, &projects);
    let stops: Vec<Option<&Stop>> = got.owners.iter().map(|o| o.stop.as_ref()).collect();
    let terminal = Stop::Terminal {
        pty: "pty-1".into(),
    };
    let service = Stop::Service {
        project_id: "p1".into(),
        service: "web".into(),
    };
    assert_eq!(
        stops,
        [Some(&terminal), Some(&service), None, None, None, None]
    );
    use What::{Agent, App, Atlas, Service};
    let kinds: Vec<&What> = got.owners.iter().map(|o| &o.kind).collect();
    assert_eq!(kinds, [&Agent, &Service, &Agent, &Agent, &App, &Atlas]);
    let outside: Vec<bool> = got.owners.iter().map(|o| o.outside).collect();
    assert_eq!(outside, [false, false, false, false, true, false]);
    let fresh = serde_json::to_value(&got).unwrap();
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../apps/desktop/src/lib/__fixtures__/machine-why.json"
    );
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        // Tab-indented, as `bun fmt --check src` wants the committed file.
        let mut buf = Vec::new();
        let tabs = serde_json::ser::PrettyFormatter::with_indent(b"\t");
        let mut ser = serde_json::Serializer::with_formatter(&mut buf, tabs);
        serde::Serialize::serialize(&fresh, &mut ser).unwrap();
        std::fs::write(path, String::from_utf8(buf).unwrap() + "\n").unwrap();
    }
    let committed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(committed, fresh, "stale fixture: UPDATE_FIXTURES=1");
}
