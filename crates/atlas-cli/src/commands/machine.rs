//! `atlas machine status|why|incidents`: what the computer is short of, who is using it and when it ran out of memory
//! (`atlas_core::machine`).

use anyhow::Result;
use atlas_core::heavy::Hold;
use atlas_core::machine::incidents::{self, Incidents};
use atlas_core::machine::{self, Facts, Status, Why, why};
use atlas_i18n::t;
use clap::Subcommand;

use super::AtlasCommand;

/// Owners and, of each, programs a person is shown; `--json` has them all.
const GROUPS_SHOWN: usize = 12;
const RUNS_SHOWN: usize = 3;

#[derive(Debug, Subcommand)]
pub enum MachineCommands {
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
    /// The last times the computer ran out of memory, from the reports of the OS
    Incidents {
        #[arg(long)]
        json: bool,
    },
}

impl AtlasCommand for MachineCommands {
    async fn run(self) -> Result<()> {
        match self {
            Self::Status { json } => {
                let st = machine::status();
                if json {
                    println!("{}", serde_json::to_string_pretty(&st)?);
                } else {
                    print!("{}", render_status(&st));
                }
            }
            Self::Why { json } => {
                let w = machine::why();
                if json {
                    println!("{}", serde_json::to_string_pretty(&w)?);
                } else {
                    print!("{}", render_why(&w));
                }
            }
            Self::Incidents { json } => {
                let found = incidents::read();
                if json {
                    println!("{}", serde_json::to_string_pretty(&found)?);
                } else {
                    print!("{}", render_incidents(&found));
                }
            }
        }
        Ok(())
    }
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
        Some(Hold::Load { .. }) => {
            t!("cmd_machine_overloaded", load = load, cores = f.cores)
        }
        // Little free, the OS under pressure or swap growing: all are memory.
        Some(_) => t!("cmd_machine_short_memory", pct = pct),
        None => t!("cmd_machine_fine", load = load, cores = f.cores, pct = pct),
    }
}

fn render_status(st: &Status) -> String {
    let mut s = format!(
        "{}\n{}\n",
        headline(&st.facts),
        t!(
            "cmd_machine_queue",
            running = st.heavy.running.len(),
            queued = st.heavy.queued.len()
        )
    );
    if let Some(d) = &st.facts.disk {
        s.push_str(&t!(
            "cmd_machine_disk",
            free = gib(d.free_bytes),
            total = gib(d.total_bytes)
        ));
        s.push('\n');
    }
    s
}

fn owner(g: &why::Group) -> String {
    let mut s = g.name.clone();
    if let Some(p) = &g.project {
        s = format!("{s} · {p}");
    }
    if g.session.is_none() {
        s = format!("{s} [{}]", t!("cmd_machine_outside"));
    }
    if g.suspected {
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

fn render_why(w: &Why) -> String {
    let mut s = headline(&w.facts);
    s.push('\n');
    if let Some(g) = w.groups.first() {
        s.push_str(&t!(
            "cmd_machine_most",
            name = owner(g),
            cpu = num(g.cpu, 0),
            mem = gib(g.mem)
        ));
        s.push('\n');
    }
    if w.facts.short_of().is_some() {
        s.push_str(&t!("cmd_machine_next"));
        s.push('\n');
    }
    // Every session is listed; of the rest, the heaviest.
    let mut outside = 0;
    for g in &w.groups {
        outside += usize::from(g.session.is_none());
        if g.session.is_none() && outside > GROUPS_SHOWN {
            continue;
        }
        s.push_str(&format!(
            "\n{}  {}% CPU  {}\n",
            owner(g),
            num(g.cpu, 0),
            gib(g.mem)
        ));
        for r in g.runs.iter().take(RUNS_SHOWN) {
            s.push_str(&format!(
                "  {}: {} ×{}  {}% CPU  {}\n",
                kind(r.what),
                r.name,
                r.processes,
                num(r.cpu, 0),
                gib(r.mem)
            ));
        }
    }
    s
}

fn render_incidents(found: &Incidents) -> String {
    let mut s = String::new();
    if found.incidents.is_empty() && found.unreadable == 0 {
        s = t!("cmd_machine_no_incidents") + "\n";
    }
    for i in &found.incidents {
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_millis(i.at);
        let at = atlas_core::time::local_date_hm(at);
        s.push_str(&if i.short_of_memory {
            t!("cmd_machine_incident", at = at, count = i.killed)
        } else {
            t!("cmd_machine_over_limit", at = at, count = i.killed)
        });
        s.push('\n');
        s.push_str(&if i.source == "jetsam" {
            t!("cmd_machine_held")
        } else {
            t!("cmd_machine_ended")
        });
        s.push('\n');
        for p in &i.top {
            s.push_str(&format!("  {} ×{}  {}\n", p.name, p.processes, gib(p.mem)));
        }
    }
    if found.unreadable > 0 {
        s.push_str(&t!("cmd_machine_unreadable", count = found.unreadable));
        s.push('\n');
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(session: Option<&str>, name: &str, suspected: bool) -> why::Group {
        why::Group {
            session: session.map(Into::into),
            name: name.into(),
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

    #[test]
    fn a_person_reads_when_memory_ran_out_and_what_held_it() {
        let out = render_incidents(&Incidents {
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
            }],
            unreadable: 2,
        });
        assert!(out.contains("processes ended: 1245."), "{out}");
        assert!(
            out.contains("Memory held then:\n  bun ×63  3.0 GiB"),
            "{out}"
        );
        assert!(out.contains("could not be read: 2."), "{out}");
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
        };
        let out = render_why(&w);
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
