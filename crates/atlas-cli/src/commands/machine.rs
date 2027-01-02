//! `atlas machine status|why|incidents`: what the computer is short of, who is using it and when it ran out of memory
//! (`atlas_core::machine`).

use anyhow::Result;
use atlas_core::machine::incidents::{self, Incidents};
use atlas_core::machine::{self, Facts, Short, Status, Why, why};
use atlas_host::client::HostClient;
use atlas_host::paths;
use atlas_i18n::t;
use atlas_look::{Mark, Out, Tone};
use clap::Subcommand;
use serde_json::{Value, json};

use super::AtlasCommand;

/// Owners and, of each, programs a person is shown; `--json` has them all.
const GROUPS_SHOWN: usize = 12;
const RUNS_SHOWN: usize = 3;
const INCIDENTS_TOLD: usize = 3;

#[derive(Debug, Subcommand)]
pub enum MachineCommands {
    /// The machine-wide queue of heavy jobs (builds, test suites): who runs, who waits
    Queue {
        #[command(subcommand)]
        command: super::heavy::HeavyCommands,
    },
    /// The task cache shared by every worktree: status, gc, clear
    Cache {
        #[command(subcommand)]
        command: super::cache::CacheCommands,
    },
    /// Cores, load, memory, disk and the heavy-job queue
    Status {
        #[arg(long)]
        json: bool,
    },
    /// CPU and memory by owner: agent session, project and what it runs; the rest is outside Atlas
    Why {
        #[arg(long)]
        json: bool,
    },
    #[command(flatten)]
    Computers(super::computers::ComputerCommands),
    /// What the terminal host keeps running: every terminal and chat engine with its project, state, memory,
    /// processor and age. End one with `atlas term kill <id>` or `atlas chat stop <conversation> --end`
    Sessions {
        #[arg(long)]
        json: bool,
        /// End the engines of the chats that are at rest; each resumes its session with the next message
        #[arg(long)]
        suspend_idle: bool,
    },
    /// The last times the computer ran out of memory, from the reports of the OS
    Incidents {
        #[arg(long)]
        json: bool,
    },
}

impl AtlasCommand for MachineCommands {
    async fn run(self) -> Result<()> {
        match self {
            Self::Queue { command } => command.run().await?,
            Self::Cache { command } => command.run().await?,
            Self::Computers(command) => command.run().await?,
            Self::Status { json } => {
                let st = machine::status();
                if json {
                    println!("{}", serde_json::to_string_pretty(&st)?);
                } else {
                    print!("{}", render_status(Out::stdout(), &st));
                }
            }
            Self::Why { json } => {
                let w = machine::why();
                if json {
                    println!("{}", serde_json::to_string_pretty(&w)?);
                } else {
                    print!("{}", render_why(Out::stdout(), &w));
                }
            }
            Self::Sessions { json, suspend_idle } => sessions(json, suspend_idle).await?,
            Self::Incidents { json } => {
                let found = incidents::read();
                if json {
                    println!("{}", serde_json::to_string_pretty(&found)?);
                } else {
                    print!("{}", render_incidents(Out::stdout(), &found));
                }
            }
        }
        Ok(())
    }
}

/// `running_list` of the terminal host: none runs without one, so none is started.
async fn sessions(json_output: bool, suspend_idle: bool) -> Result<()> {
    let list = match HostClient::connect_dir(&paths::base(), "cli").await {
        Ok(host) => {
            let mut list = host.call("running_list", json!({})).await?;
            if suspend_idle {
                let mut suspended = Vec::new();
                for row in list["running"].as_array().into_iter().flatten() {
                    if row["kind"] != "chat" || row["can_suspend"] != true {
                        continue;
                    }
                    let reply = host
                        .call("chat_suspend", json!({"conversation": row["id"]}))
                        .await?;
                    if reply["suspended"] == true {
                        suspended.push(row["id"].clone());
                    }
                }
                list = host.call("running_list", json!({})).await?;
                list["suspended"] = suspended.into();
            }
            list
        }
        Err(_) => json!({"running": []}),
    };
    if json_output {
        println!("{}", serde_json::to_string_pretty(&list)?);
    } else {
        print!("{}", render_sessions(Out::stdout(), &list, now_ms()));
    }
    Ok(())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

fn render_sessions(out: Out, list: &Value, now: u64) -> String {
    let rows = list["running"].as_array().map_or(&[][..], Vec::as_slice);
    let mut s = String::new();
    if let Some(ended) = list["suspended"].as_array() {
        s.push_str(&format!(
            "{}\n",
            out.line(
                Mark::Done,
                &t!("cmd_machine_suspended", count = ended.len())
            )
        ));
    }
    if rows.is_empty() {
        s.push_str(&format!("{}\n", t!("cmd_machine_sessions_none")));
        return s;
    }
    for r in rows {
        let text = |k: &str| r[k].as_str().unwrap_or_default();
        let project = text("project")
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default();
        let name = match (text("title"), text("agent")) {
            ("", "") => r["argv"][0].as_str().unwrap_or_default(),
            ("", agent) => agent,
            (title, _) => title,
        };
        let mem = r["mem"].as_u64().map_or_else(|| "-".into(), gib);
        let cpu = r["cpu"].as_f64().map_or_else(|| "-".into(), |c| num(c, 0));
        let age = r["started_ms"].as_u64().map_or_else(
            || "-".into(),
            |at| {
                let minutes = now.saturating_sub(at) / 60_000;
                if minutes < 60 {
                    format!("{minutes}m")
                } else {
                    format!("{}h{:02}m", minutes / 60, minutes % 60)
                }
            },
        );
        s.push_str(&format!(
            "{}  {}  {}\n    {}\n",
            text("kind"),
            project,
            name.chars().take(60).collect::<String>(),
            out.dim(&format!(
                "{} · {mem} · {cpu}% · {age} · {}",
                text("state"),
                text("id")
            ))
        ));
    }
    s
}

fn num(v: f64, decimals: usize) -> String {
    crate::numfmt::fixed(atlas_i18n::lang(), v, decimals)
}

fn gib(bytes: u64) -> String {
    format!("{} GiB", num(bytes as f64 / (1u64 << 30) as f64, 1))
}

fn headline(f: &Facts) -> String {
    let load = f
        .load
        .as_ref()
        .map_or_else(|| "-".into(), |l| num(l.one, 1));
    let pct = f
        .mem_available_pct
        .map_or_else(|| "-".into(), |p| p.to_string());
    match f.short_of() {
        Some(Short::Load) => t!("cmd_machine_overloaded", load = load, cores = f.cores),
        Some(Short::Memory) => t!("cmd_machine_short_memory", pct = pct),
        None => t!("cmd_machine_fine", load = load, cores = f.cores, pct = pct),
    }
}

fn render_status(out: Out, st: &Status) -> String {
    let mark = if st.facts.short_of().is_some() {
        Mark::Needs
    } else {
        Mark::Done
    };
    let queue = t!(
        "cmd_machine_queue",
        running = st.heavy.running.len(),
        queued = st.heavy.queued.len()
    );
    let mut s = format!(
        "{}\n    {}\n",
        out.told(mark, Some(Tone::Strong), &headline(&st.facts)),
        out.dim(&queue)
    );
    if let Some(d) = &st.facts.disk {
        let disk = t!(
            "cmd_machine_disk",
            free = gib(d.free_bytes),
            total = gib(d.total_bytes)
        );
        s.push_str(&format!("    {}\n", out.dim(&disk)));
    }
    s
}

fn owner(g: &why::Group) -> String {
    label(
        &g.name,
        g.project.as_deref(),
        g.pid,
        g.session.is_none() && !g.atlas,
        g.suspected,
    )
}

fn label(
    name: &str,
    project: Option<&str>,
    pid: Option<u32>,
    outside: bool,
    suspected: bool,
) -> String {
    let mut s = name.to_string();
    if let Some(p) = project {
        s = format!("{s} · {p}");
    }
    if let Some(pid) = pid {
        s = format!("{s} (pid {pid})");
    }
    if outside {
        s = format!("{s} [{}]", t!("cmd_machine_outside"));
    }
    if suspected {
        s = format!("{s} [{}]", t!("cmd_machine_suspected"));
    }
    s
}

fn kind(w: why::What) -> String {
    match w {
        why::What::Agent => t!("cmd_machine_what_agent"),
        why::What::Tests => t!("cmd_machine_what_tests"),
        why::What::Build => t!("cmd_machine_what_build"),
        why::What::DevServer => t!("cmd_machine_what_dev_server"),
        why::What::Browser => t!("cmd_machine_what_browser"),
        why::What::Other => t!("cmd_machine_what_other"),
    }
}

fn render_why(out: Out, w: &Why) -> String {
    let mark = if w.facts.short_of().is_some() {
        Mark::Needs
    } else {
        Mark::Done
    };
    let mut s = out.told(mark, Some(Tone::Strong), &headline(&w.facts));
    s.push('\n');
    if let Some(g) = w.groups.first() {
        s.push_str("    ");
        s.push_str(&t!(
            "cmd_machine_most",
            name = owner(g),
            cpu = num(g.cpu, 0),
            mem = gib(g.mem)
        ));
        s.push('\n');
    }
    if w.facts.short_of().is_some() {
        s.push_str("    ");
        s.push_str(&t!("cmd_machine_next"));
        s.push('\n');
    }
    if !w.outside_queue.is_empty() {
        s.push('\n');
        s.push_str("  ");
        s.push_str(&t!("cmd_machine_outside_queue"));
        s.push('\n');
        for o in &w.outside_queue {
            s.push_str(&format!(
                "    {}  {} (pid {})  {}s  {}% CPU  {}\n",
                o.tool,
                o.project.as_deref().unwrap_or("?"),
                o.pid,
                o.seconds,
                num(o.cpu, 0),
                gib(o.mem)
            ));
            s.push_str(&format!(
                "      {}\n",
                t!("cmd_machine_queue_it", command = &o.queued)
            ));
            s.push_str(&format!(
                "      {}\n",
                t!("cmd_machine_declare_it", line = &o.atlas_yaml)
            ));
        }
    }
    // Every session is listed; of the rest, the heaviest.
    let mut outside = 0;
    for g in &w.groups {
        let other = g.session.is_none() && !g.atlas;
        outside += usize::from(other);
        if other && outside > GROUPS_SHOWN {
            continue;
        }
        s.push('\n');
        s.push_str(&out.fit(&format!(
            "  {}  {}% CPU  {}",
            out.strong(&owner(g)),
            num(g.cpu, 0),
            gib(g.mem)
        )));
        s.push('\n');
        for r in g.runs.iter().take(RUNS_SHOWN) {
            s.push_str(&out.fit(&format!(
                "    {}: {} ×{}  {}% CPU  {}",
                kind(r.what),
                r.name,
                r.processes,
                num(r.cpu, 0),
                gib(r.mem)
            )));
            s.push('\n');
        }
    }
    s
}

fn render_incidents(out: Out, found: &Incidents) -> String {
    let mut s = String::new();
    if found.incidents.is_empty() && found.unreadable == 0 {
        s = out.told(Mark::Done, None, &t!("cmd_machine_no_incidents")) + "\n";
    }
    // The newest come first: they are told in full, the older ones by their line alone.
    for (nth, i) in found.incidents.iter().enumerate() {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis(i.at);
        let at = atlas_core::time::local_date_hm(at);
        let title = if i.source == "atlas" {
            t!("cmd_machine_critical", at = at)
        } else if i.short_of_memory {
            t!("cmd_machine_incident", at = at, count = i.killed)
        } else {
            t!("cmd_machine_over_limit", at = at, count = i.killed)
        };
        s.push_str(&out.told(Mark::Needs, None, &title));
        s.push('\n');
        if nth >= INCIDENTS_TOLD {
            continue;
        }
        // Who (the recorder's session and project) before what (the OS's program names).
        if let Some(frame) = i.before.last() {
            s.push_str("    ");
            s.push_str(&t!("cmd_machine_before"));
            s.push('\n');
            for c in &frame.consumers {
                s.push_str(&out.fit(&format!(
                    "      {}  {}% CPU  {}",
                    label(
                        &c.name,
                        c.project.as_deref(),
                        c.pid,
                        c.session.is_none() && !c.atlas,
                        c.suspected
                    ),
                    num(c.cpu, 0),
                    gib(c.mem)
                )));
                s.push('\n');
            }
        }
        if !i.top.is_empty() {
            s.push_str("    ");
            s.push_str(&if i.source == "jetsam" {
                t!("cmd_machine_held")
            } else {
                t!("cmd_machine_ended")
            });
            s.push('\n');
        }
        for p in &i.top {
            s.push_str(&out.fit(&format!(
                "      {} ×{}  {}",
                p.name,
                p.processes,
                gib(p.mem)
            )));
            s.push('\n');
        }
    }
    if found.unreadable > 0 {
        s.push_str("  ");
        s.push_str(&t!("cmd_machine_unreadable", count = found.unreadable));
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use atlas_core::machine::recorder;

    fn group(session: Option<&str>, name: &str, suspected: bool) -> why::Group {
        why::Group {
            atlas: false,
            session: session.map(Into::into),
            name: name.into(),
            pid: None,
            project: Some("atlas".into()),
            suspected,
            processes: 1,
            cpu: 250.0,
            mem: 2 << 30,
            runs: vec![why::Run {
                what: why::What::Tests,
                name: "bun".into(),
                processes: 1,
                cpu: 250.0,
                mem: 2 << 30,
            }],
        }
    }

    // The queue starts waiting at 0.75 x cores; a person is not "overloaded" there.
    #[test]
    fn the_headline_says_overloaded_or_short_only_when_a_person_would() {
        let facts = |one: f64, free: u8, pressure| Facts {
            at: 0,
            cores: 12,
            load: Some(machine::Load {
                one,
                five: one,
                fifteen: one,
            }),
            mem_available_pct: Some(free),
            mem_total_bytes: None,
            pressure,
            swap_used_bytes: None,
            disk: None,
        };
        use atlas_core::sys::PressureLevel::{Critical, Ok, Warn};
        let nothing = |f| headline(&f).starts_with("Nothing is short right now");
        assert!(nothing(facts(9.1, 40, Some(Ok))));
        assert!(nothing(facts(12.0, 15, None)));
        assert!(headline(&facts(12.5, 60, Some(Ok))).contains("overloaded"));
        for f in [
            facts(2.0, 60, Some(Warn)),
            facts(2.0, 60, Some(Critical)),
            facts(2.0, 9, None),
        ] {
            assert!(headline(&f).contains("short of memory"), "{}", headline(&f));
        }
    }

    #[test]
    fn a_person_reads_when_memory_ran_out_and_what_held_it() {
        let out = render_incidents(
            Out::plain(),
            &Incidents {
                incidents: vec![incidents::Incident {
                    at: 0,
                    source: "jetsam",
                    short_of_memory: true,
                    killed: 1245,
                    reasons: Default::default(),
                    free_bytes: None,
                    compressed_bytes: None,
                    top: vec![incidents::Program {
                        name: "bun".into(),
                        processes: 63,
                        mem: 3 << 30,
                    }],
                    before: Vec::new(),
                }],
                unreadable: 2,
            },
        );
        assert!(out.contains("processes ended: 1245."), "{out}");
        assert!(
            out.contains("Memory held then:\n      bun ×63  3.0 GiB"),
            "{out}"
        );
        assert!(out.contains("could not be read: 2."), "{out}");
    }

    #[test]
    fn an_incident_the_recorder_saw_names_the_session_and_project_that_held_the_memory() {
        let out = render_incidents(
            Out::plain(),
            &Incidents {
                incidents: vec![incidents::Incident {
                    at: 0,
                    source: "atlas",
                    short_of_memory: true,
                    killed: 0,
                    reasons: Default::default(),
                    free_bytes: None,
                    compressed_bytes: None,
                    top: Vec::new(),
                    before: vec![recorder::Frame {
                        at: 0,
                        consumers: vec![recorder::Consumer {
                            atlas: false,
                            session: None,
                            name: "omp".into(),
                            pid: Some(77),
                            project: Some("r2k".into()),
                            suspected: true,
                            cpu: 80.0,
                            mem: 5 << 30,
                            programs: Vec::new(),
                        }],
                    }],
                }],
                unreadable: 0,
            },
        );
        assert!(out.contains("memory pressure turned critical."), "{out}");
        assert!(
            out.contains("omp · r2k (pid 77) [outside Atlas] [suspected]  80% CPU  5.0 GiB"),
            "{out}"
        );
        assert!(!out.contains("Memory held then"), "{out}");
    }

    #[test]
    fn a_person_reads_who_is_heaviest_and_what_is_a_guess() {
        let w = Why {
            facts: Facts {
                at: 0,
                cores: 12,
                load: None,
                mem_available_pct: Some(80),
                mem_total_bytes: None,
                pressure: None,
                swap_used_bytes: None,
                disk: None,
            },
            total: why::Total::default(),
            groups: vec![group(Some("s1"), "omp", false), group(None, "claude", true)],
            outside_queue: Vec::new(),
        };
        let out = render_why(Out::plain(), &w);
        assert!(
            out.contains("Most of it: omp · atlas, 250% CPU and 2.0 GiB of memory."),
            "{out}"
        );
        assert!(
            out.contains("claude · atlas [outside Atlas] [suspected]"),
            "{out}"
        );
        assert!(out.contains("tests: bun ×1"), "{out}");
        assert!(!out.contains("omp · atlas [outside"), "{out}");
    }
}
