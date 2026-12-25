//! The Machine view (#129): why the machine is slow and what each agent runs, in one report.
//! Load and memory with the heavy gates' thresholds, the heavy-job queue and its run history, the
//! services using the most memory, the processes of every terminal (agents included) and the task
//! cache (#126: hit rate, time saved, size against its cap, per project).
//!
//! `atlas_core::machine::view` builds the report; `machine_report` only gathers its inputs.

use std::collections::HashMap;
use std::sync::Arc;

use atlas_core::heavy::{self, Dir, Gates};
use atlas_core::machine::view::{Inputs, Report, ServiceUse, TermUse, aggregate};
#[cfg(test)]
use atlas_core::machine::view::{TOP_CACHE_PROJECTS, TOP_SERVICES, cache_view};
use atlas_core::sys;
use atlas_core::taskcache::{Cache, Freed};
use atlas_tui::runtime::usage;
use atlas_tui::status;
use serde_json::{Value, json};

use crate::host::{HostHub, LOCAL};
use crate::registry::Entry;

/// `atlas cache clear`: the same call, so the CLI and the drawer cannot disagree on what it deletes.
fn clear(cache: &Cache) -> Freed {
    cache.clear()
}

/// Empty the task cache (entries, blobs and counters), as `atlas cache clear` does. The drawer asks
/// first; returns what was freed.
#[tauri::command]
pub async fn cache_clear() -> Result<Freed, String> {
    tauri::async_runtime::spawn_blocking(|| clear(&Cache::default_cache()))
        .await
        .map_err(|e| e.to_string())
}

/// The program line of a `pty_list` entry: argv, else the title, else `terminal`.
fn command_of(p: &Value) -> String {
    let argv: Vec<&str> = p["argv"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    if argv.is_empty() {
        p["title"].as_str().unwrap_or("terminal").to_string()
    } else {
        argv.join(" ")
    }
}

/// The running terminals of a `pty_list` reply with the usage of their process trees.
/// A terminal that has exited, or has no pid, is not listed.
fn terminals_of(list: &Value, usage: &HashMap<String, usage::Usage>) -> Vec<TermUse> {
    list["ptys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["exited"].is_null())
        .filter_map(|p| {
            let pty = p["pty"].as_str()?.to_string();
            let u = usage.get(&pty);
            Some(TermUse {
                pid: p["pid"].as_u64()? as u32,
                cwd: p["cwd"].as_str().unwrap_or_default().to_string(),
                command: command_of(p),
                created_at: p["created_at"].as_u64().unwrap_or(0),
                mem: u.map(|u| u.mem),
                cpu: u.map(|u| f64::from(u.cpu)),
                pty,
            })
        })
        .collect()
}

/// Name of a registry entry's project for the list (the folder, as the sidebar shows it).
fn project_name(e: &Entry) -> String {
    std::path::Path::new(&e.root)
        .file_name()
        .map_or_else(|| e.root.clone(), |n| n.to_string_lossy().into_owned())
}

/// The machine: load, memory, the heavy queue and its history, services by memory, terminals by
/// memory. Cheap enough to poll every few seconds while the view is open (a `ps`, a few small
/// files), and run off the async runtime: reading the registry and status files blocks.
#[tauri::command]
pub async fn machine_report(hub: tauri::State<'_, Arc<HostHub>>) -> Result<Report, String> {
    // The local host's terminals; a host that cannot be asked is an empty list here (the view is
    // about this machine, and the rest of the report is still worth showing).
    let list = match hub.client(LOCAL).await {
        Ok(c) => c.call("pty_list", json!({})).await.unwrap_or(json!({})),
        Err(_) => json!({}),
    };
    let roots: Vec<(String, u32)> = list["ptys"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["exited"].is_null())
        .filter_map(|p| Some((p["pty"].as_str()?.to_string(), p["pid"].as_u64()? as u32)))
        .collect();
    let usage = usage::sample(&roots).await;
    tauri::async_runtime::spawn_blocking(move || gather(&terminals_of(&list, &usage)))
        .await
        .map_err(|e| e.to_string())
}

fn gather(terminals: &[TermUse]) -> Report {
    let dir = Dir::default_dir();
    let services: Vec<ServiceUse> = crate::registry::load()
        .unwrap_or_default()
        .iter()
        .filter(|e| !e.is_remote())
        .filter_map(|e| {
            let snap = status::live_snapshot(std::path::Path::new(&e.root)).ok()?;
            let name = project_name(e);
            Some(
                snap.services
                    .into_iter()
                    .filter_map(move |r| r.service_use(&e.id, &name)),
            )
        })
        .flatten()
        .collect();
    aggregate(Inputs {
        at: heavy::now_ms(),
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
        load: sys::load_avg(),
        mem_available_pct: sys::mem_available_pct(),
        mem_total_bytes: sys::mem_total_bytes(),
        gates: Gates::from_env(),
        heavy: dir.status(heavy::slots()),
        runs: dir.runs(),
        services,
        terminals: terminals.to_vec(),
        cache: Cache::default_cache().status(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::heavy::{Entry as QueueEntry, Job, LabelRuns, State, Status};
    use atlas_core::taskcache;
    use atlas_tui::runtime::manager::MemoryFacts;
    use atlas_tui::status::ServiceRow;

    const MB: u64 = 1 << 20;

    fn row(
        name: &str,
        state: &str,
        rss_mb: Option<u64>,
        budget: &str,
        trend: Option<(&str, f64)>,
    ) -> ServiceRow {
        let mut v = json!({
            "state": state,
            "memory_rss": rss_mb.map(|m| m * MB),
            "budget_state": budget,
        });
        if let Some((d, r)) = trend {
            v["memory_trend"] = json!(d);
            v["memory_trend_mb_min"] = json!(r);
        }
        ServiceRow {
            name: name.into(),
            state: state.into(),
            port: None,
            hostname: None,
            url: None,
            health: None,
            exit_code: None,
            restarts: 0,
            uptime_s: None,
            mem_mb: None,
            cpu: Some(12),
            started_at: None,
            note: None,
            off: false,
            port_conflict: None,
            ready: None,
            probe_error: None,
            unhealthy_since: None,
            unhealthy_misses: None,
            unhealthy_lines: Vec::new(),
            memory: MemoryFacts::from_json(&v),
        }
    }

    fn queue(running: usize, queued: usize) -> Status {
        let job = |n: usize, state: State| QueueEntry {
            job: Job {
                id: format!("{n:013}-4242-0000"),
                pid: 4242,
                user: "mvilacad".into(),
                label: "gate".into(),
                command: "bun run check".into(),
                cwd: "/work/atlas-wt-a".into(),
                project: "atlas-wt-a".into(),
                state,
                queued_at: 1_763_040_000_000,
                started_at: (state == State::Running).then_some(1_763_040_004_000),
                slot: (state == State::Running).then_some(0),
                peak_bytes: None,
                mem_bytes: None,
                hold: None,
                held_since: None,
                owner_pid: None,
                owner_start: None,
            },
            age_s: 61,
            avg_s: Some(240),
            eta_s: Some(179),
            owner_alive: None,
        };
        Status {
            slots: 2,
            running: (0..running).map(|n| job(n, State::Running)).collect(),
            queued: (0..queued).map(|n| job(100 + n, State::Queued)).collect(),
            load: Some(3.5),
            mem_available_pct: Some(42),
            pressure: Default::default(),
        }
    }

    fn pty(id: &str, pid: u64, argv: &[&str], exited: bool) -> Value {
        json!({
            "pty": id, "pid": pid, "cwd": "/work/atlas-wt-a", "argv": argv, "title": "zsh",
            "created_at": 1_763_040_000, "exited": exited.then(|| json!({"code": 0})),
        })
    }

    /// Rows as `gather` hands them to the report.
    fn services<const N: usize>(projects: [(&str, &str, Vec<ServiceRow>); N]) -> Vec<ServiceUse> {
        projects
            .into_iter()
            .flat_map(|(id, name, rows)| {
                rows.into_iter()
                    .filter_map(move |r| r.service_use(id, name))
            })
            .collect()
    }

    fn inputs() -> Inputs {
        let list = json!({"ptys": [
            pty("p1", 100, &["omp", "--auto-approve"], false),
            pty("p2", 200, &[], false),
            pty("p3", 300, &["zsh"], true),
        ]});
        let usage = HashMap::from([
            (
                "p1".to_string(),
                usage::Usage {
                    mem: 900 * MB,
                    cpu: 85.5,
                },
            ),
            (
                "p2".to_string(),
                usage::Usage {
                    mem: 40 * MB,
                    cpu: 0.0,
                },
            ),
        ]);
        Inputs {
            at: 1_763_040_065_000,
            cores: 12,
            load: Some((3.5, 4.0, 2.5)),
            mem_available_pct: Some(42),
            mem_total_bytes: Some(24 << 30),
            gates: Gates::from_inputs(None, None, None, None, 12),
            heavy: queue(1, 2),
            runs: vec![LabelRuns {
                label: "gate".into(),
                secs: vec![240, 300, 270],
            }],
            services: services([
                (
                    "a1",
                    "atlas",
                    vec![
                        row("web", "running", Some(315), "ok", Some(("flat", 0.0))),
                        row(
                            "api",
                            "degraded",
                            Some(1360),
                            "warn",
                            Some(("rising", 360.0)),
                        ),
                        row("lab", "stopped", None, "ok", None),
                    ],
                ),
                (
                    "u1",
                    "ui",
                    vec![row("docs", "running", Some(600), "ok", None)],
                ),
            ]),
            terminals: terminals_of(&list, &usage),
            cache: cache_status(),
        }
    }

    const DAY: u64 = 86_400_000;

    /// A status as `Cache::status` returns it: 3 hits (2 recent, 1 old), 1 miss, two projects.
    fn cache_status() -> taskcache::Status {
        let totals = |hits, misses, saved_ms| taskcache::stats::Totals {
            hits,
            misses,
            saved_ms,
        };
        let mut stats = taskcache::Stats {
            total: totals(3, 1, 30_000),
            ..Default::default()
        };
        stats.projects.insert("atlas".into(), totals(1, 1, 5_000));
        stats.projects.insert("ui".into(), totals(2, 0, 25_000));
        stats
            .days
            .insert((1_763_040_065_000 / DAY).to_string(), totals(2, 0, 12_000));
        stats.days.insert(
            (1_763_040_065_000 / DAY - 20).to_string(),
            totals(1, 0, 18_000),
        );
        taskcache::Status {
            dir: "/home/me/.atlas/cache".into(),
            entries: 7,
            bytes: 512 * MB,
            max_bytes: 2048 * MB,
            stats,
        }
    }

    // Regression: two registered folders with one name, each running `web`, gave the Machine drawer one key twice.
    #[test]
    fn services_of_two_folders_with_one_name_are_told_apart() {
        let mut i = inputs();
        let web = || vec![row("web", "running", Some(10), "ok", None)];
        i.services = services([("e1", "app", web()), ("e2", "app", web())]);
        let r = aggregate(i);
        let ids: Vec<_> = r.services.iter().map(|s| s.project_id.as_str()).collect();
        assert_eq!(ids, ["e1", "e2"]);
    }

    #[test]
    fn services_are_ranked_by_memory_and_a_stopped_one_is_left_out() {
        let r = aggregate(inputs());
        let names: Vec<_> = r
            .services
            .iter()
            .map(|s| (s.project.as_str(), s.name.as_str()))
            .collect();
        assert_eq!(names, [("atlas", "api"), ("ui", "docs"), ("atlas", "web")]);
        let api = &r.services[0];
        assert_eq!(api.memory_rss, Some(1360 * MB));
        assert_eq!(api.memory_trend.as_deref(), Some("rising"));
        assert_eq!(api.budget_state, "warn");
        // No trend yet reads as none, and a budget never reported reads as ok.
        assert_eq!(r.services[1].memory_trend, None);
        assert_eq!(r.services[1].budget_state, "ok");
    }

    #[test]
    fn only_the_heaviest_services_are_listed() {
        let mut i = inputs();
        let many: Vec<ServiceRow> = (0..20)
            .map(|n| row(&format!("s{n}"), "running", Some(100 + n), "ok", None))
            .collect();
        i.services = services([("b1", "big", many)]);
        let r = aggregate(i);
        assert_eq!(r.services.len(), TOP_SERVICES);
        assert_eq!(r.services[0].name, "s19", "heaviest first");
    }

    #[test]
    fn exited_terminals_are_dropped_and_the_rest_ranked_by_memory() {
        let r = aggregate(inputs());
        let t: Vec<_> = r
            .terminals
            .iter()
            .map(|t| (t.pty.as_str(), t.command.as_str()))
            .collect();
        // p3 exited; p2 has no argv, so its command is the title.
        assert_eq!(t, [("p1", "omp --auto-approve"), ("p2", "zsh")]);
        assert_eq!(r.terminals[0].mem, Some(900 * MB));
        assert_eq!(r.terminals[0].cpu, Some(85.5));
    }

    #[test]
    fn a_terminal_that_could_not_be_sampled_has_no_numbers_and_ranks_last() {
        let list = json!({"ptys": [pty("a", 1, &["a"], false), pty("b", 2, &["b"], false)]});
        let usage = HashMap::from([("b".to_string(), usage::Usage { mem: MB, cpu: 1.0 })]);
        let mut i = inputs();
        i.terminals = terminals_of(&list, &usage);
        let r = aggregate(i);
        assert_eq!(r.terminals[0].pty, "b");
        assert_eq!((r.terminals[1].mem, r.terminals[1].cpu), (None, None));
    }

    #[test]
    fn the_gate_view_names_what_holds_a_job_back() {
        // Defaults on 12 cores: load < 9, plus the 6 cores (12 over 2 slots) of the one job that runs, at least 20 percent free.
        let ok = aggregate(inputs());
        assert_eq!(
            (ok.gates.max_load, ok.gates.min_mem_pct, ok.gates.holding),
            (Some(15.0), Some(20), None)
        );

        let mut busy = inputs();
        busy.load = Some((15.5, 15.5, 15.5));
        assert_eq!(aggregate(busy).gates.holding, Some("load"));

        // Memory is reported before load: it freezes a machine, a busy CPU only slows it.
        let mut both = inputs();
        both.load = Some((15.5, 15.5, 15.5));
        both.mem_available_pct = Some(10);
        assert_eq!(aggregate(both).gates.holding, Some("memory"));

        // A reading the OS cannot give never holds a job.
        let mut blind = inputs();
        blind.load = None;
        blind.mem_available_pct = None;
        let r = aggregate(blind);
        assert_eq!((r.gates.holding, r.load.is_none()), (None, true));
    }

    #[test]
    fn run_history_summarises_each_label_and_skips_an_empty_one() {
        let mut i = inputs();
        i.runs.push(LabelRuns {
            label: "ghost".into(),
            secs: vec![],
        });
        let r = aggregate(i);
        assert_eq!(
            r.history.len(),
            1,
            "a label with no runs has nothing to show"
        );
        let h = &r.history[0];
        assert_eq!(
            (h.label.as_str(), h.avg_s, h.last_s, h.max_s),
            ("gate", 270, 270, 300)
        );
        assert_eq!(h.secs, [240, 300, 270]);
    }

    #[test]
    fn cache_view_has_hit_rate_time_saved_and_projects_by_time_saved() {
        let c = aggregate(inputs()).cache;
        assert_eq!((c.entries, c.bytes, c.max_bytes), (7, 512 * MB, 2048 * MB));
        assert_eq!((c.hits, c.misses), (3, 1));
        assert_eq!(c.hit_rate, Some(75));
        assert_eq!(c.saved_ms, 30_000);
        // Only the 12 s of the last week: the 18 s hit was 20 days ago.
        assert_eq!(c.saved_7d_ms, 12_000);
        // The project that saved the most first, not alphabetical.
        let names: Vec<_> = c.projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["ui", "atlas"]);
        assert_eq!(c.projects[0].hit_rate, Some(100));
        assert_eq!(c.projects[1].hit_rate, Some(50));
    }

    #[test]
    fn cache_view_of_an_unused_cache_has_no_hit_rate_and_no_projects() {
        let mut st = cache_status();
        st.stats = taskcache::Stats::default();
        st.entries = 0;
        let mut i = inputs();
        i.cache = st;
        let c = aggregate(i).cache;
        assert_eq!((c.hits, c.misses, c.hit_rate), (0, 0, None));
        assert_eq!((c.saved_ms, c.saved_7d_ms), (0, 0));
        assert!(c.projects.is_empty());
    }

    #[test]
    fn only_the_best_projects_are_listed() {
        let mut st = cache_status();
        for n in 0..20u64 {
            st.stats.projects.insert(
                format!("p{n:02}"),
                taskcache::stats::Totals {
                    hits: 1,
                    misses: 0,
                    saved_ms: 100 + n,
                },
            );
        }
        let mut i = inputs();
        i.cache = st;
        let c = aggregate(i).cache;
        assert_eq!(c.projects.len(), TOP_CACHE_PROJECTS);
        assert_eq!(c.projects[0].name, "ui", "most time saved first");
    }

    // Guards #129: the report reads the REAL store (`ATLAS_CACHE_DIR` moves it), written through
    // the cache's own API, so a change of the on-disk stats shape breaks this and not the drawer.
    #[test]
    fn the_report_reads_hits_and_misses_from_a_real_store() {
        use atlas_core::taskcache::{Cache, Chunk, Run, Spec, Stream};
        let t = tempfile::tempdir().unwrap();
        let cache = Cache::at(t.path().join("store"), 64 << 20);
        let work = t.path().join("work");
        std::fs::create_dir_all(work.join("src")).unwrap();
        std::fs::write(work.join("src/a.rs"), "x").unwrap();
        let spec = Spec {
            cwd: work,
            argv: vec!["cargo".into(), "test".into()],
            inputs: vec!["src/**".into()],
            outputs: vec![],
            env: vec![],
            tools: vec![],
        };
        let key = spec.key().unwrap();
        let run = Run {
            project: "demo".into(),
            label: "test".into(),
            command: "cargo test".into(),
            exit: 0,
            duration_ms: 9_000,
            log: vec![Chunk {
                stream: Stream::Stdout,
                bytes: b"ok\n".to_vec(),
            }],
        };
        cache.record(&key, &spec, &run).unwrap();
        let entry = cache.lookup(&key).unwrap();
        cache.note_hit(&entry, &key);
        cache.note_hit(&entry, &key);

        let mut i = inputs();
        i.at = heavy::now_ms();
        i.cache = cache.status();
        let c = aggregate(i).cache;
        assert_eq!((c.entries, c.hits, c.misses), (1, 2, 1));
        assert_eq!(c.hit_rate, Some(67));
        assert_eq!((c.saved_ms, c.saved_7d_ms), (18_000, 18_000));
        assert_eq!(c.max_bytes, 64 << 20);
        assert_eq!(c.projects[0].name, "demo");
    }

    // `cache_clear` is `atlas cache clear`: the same `Cache::clear`, and it returns what was freed.
    #[test]
    fn clearing_the_cache_empties_it_and_says_what_was_freed() {
        use atlas_core::taskcache::{Cache, Chunk, Run, Spec, Stream};
        let t = tempfile::tempdir().unwrap();
        let cache = Cache::at(t.path().join("store"), 64 << 20);
        let spec = Spec {
            cwd: t.path().to_path_buf(),
            argv: vec!["echo".into()],
            inputs: vec![],
            outputs: vec![],
            env: vec![],
            tools: vec![],
        };
        let key = spec.key().unwrap();
        let run = Run {
            project: "demo".into(),
            label: "echo".into(),
            command: "echo".into(),
            exit: 0,
            duration_ms: 1,
            log: vec![Chunk {
                stream: Stream::Stdout,
                bytes: b"hi\n".to_vec(),
            }],
        };
        cache.record(&key, &spec, &run).unwrap();
        let freed = clear(&cache);
        assert_eq!(freed.entries, 1);
        assert!(freed.bytes > 0);
        let after = cache_view(&cache.status(), heavy::now_ms());
        assert_eq!((after.entries, after.hits, after.saved_ms), (0, 0, 0));
    }

    // Contract: `apps/desktop/src/lib/__fixtures__/machine-report.json` is the REAL serialization of
    // what the `machine_report` command returns; `panel/machine.test.ts` feeds it to the view's own
    // logic. `UPDATE_FIXTURES=1` regenerates it.
    #[test]
    fn machine_report_fixture_is_the_real_serialization() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/desktop/src/lib/__fixtures__/machine-report.json");
        let fresh = serde_json::to_value(aggregate(inputs())).unwrap();
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            // Tab-indented, as `bun fmt --check src` (useTabs) wants the committed file.
            let mut buf = Vec::new();
            let mut ser = serde_json::Serializer::with_formatter(
                &mut buf,
                serde_json::ser::PrettyFormatter::with_indent(b"\t"),
            );
            serde::Serialize::serialize(&fresh, &mut ser).unwrap();
            std::fs::write(&path, String::from_utf8(buf).unwrap() + "\n").unwrap();
        }
        let committed: Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .expect("fixture missing: run with UPDATE_FIXTURES=1 to create it"),
        )
        .unwrap();
        assert_eq!(
            committed, fresh,
            "stale fixture: re-run with UPDATE_FIXTURES=1"
        );
    }
}
