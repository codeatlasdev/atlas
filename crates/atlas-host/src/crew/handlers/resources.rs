//! `crew_resources_get`, `crew_resources_set` and `crewmate_resources` (#710): the CPU, disk and heavy-job limits of the
//! server and of one crewmate, what each is set by, what the machine can apply and what a crewmate's cgroup has used.

use serde_json::{Value, json};

use super::super::approval;
use super::super::resources::{self, Effective, Source, parse_cpu, parse_hold, parse_io};
#[cfg(unix)]
use super::super::spawn::limits::LeafStats;
use super::super::spawn::limits::{Control, Controllers};
use crate::protocol::{Failure, invalid_argument};
use crate::server::Hub;

/// What the helper can apply on this machine, in words when it cannot. Asked of the helper, never assumed.
async fn controllers(hub: &Hub) -> Controllers {
    #[cfg(unix)]
    {
        let Some(setup) = hub.crew.store.isolation().cloned() else {
            return Controllers::off(
                "crewmates do not run as their own users here (no spawn helper)",
            );
        };
        let asked = tokio::task::spawn_blocking(move || {
            super::super::spawn::client::Client::at(&setup.socket).controllers()
        })
        .await;
        match asked {
            Ok(Ok(c)) => c,
            Ok(Err(e)) => Controllers::off(format!("the spawn helper did not answer: {e}")),
            Err(e) => Controllers::off(format!("the spawn helper check failed: {e}")),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = hub;
        Controllers::off("CPU and disk limits need a Linux server")
    }
}

/// The `applies` object: which limits this server can keep, and why not.
fn applies_json(c: &Controllers) -> Value {
    let control = |c: &Control| json!(c);
    json!({"cpu": control(&c.cpu), "io": control(&c.io), "heavy": {"available": true}})
}

fn server_defaults_json(hub: &Hub) -> Value {
    let r = hub.crew.store.server_resources();
    let mut v = json!({});
    if let Some(x) = r.agent_cpu_max_pct {
        v["agent_cpu_max_pct"] = json!(x);
    }
    if let Some(x) = r.agent_io_read_bps_max {
        v["agent_io_read_bps_max"] = json!(x);
    }
    if let Some(x) = r.agent_io_write_bps_max {
        v["agent_io_write_bps_max"] = json!(x);
    }
    if let Some(x) = r.agent_heavy_hold_minutes {
        v["agent_heavy_hold_minutes"] = json!(x);
    }
    v
}

/// The CPU, disk and heavy-hold numbers a `crewmate_limits_set` or a `group_update` carries, as the wire says them.
/// Absent is left as it is.
pub(crate) struct RatesIn {
    pub cpu_max_pct: Option<u32>,
    pub io_read_bps_max: Option<u64>,
    pub io_write_bps_max: Option<u64>,
    pub heavy_hold_minutes: Option<i64>,
}

/// [`RatesIn`] checked: `Some(None)` takes a setting off, `Some(Some(v))` sets it, `None` leaves it. `prefix` is `""`
/// for a crewmate and `agent_` for a group, the names the refusal quotes.
pub(crate) struct RatesChange {
    pub cpu_max_pct: Option<Option<u32>>,
    pub io_read_bps_max: Option<Option<u64>>,
    pub io_write_bps_max: Option<Option<u64>>,
    pub heavy_hold_minutes: Option<Option<u32>>,
}

impl RatesIn {
    pub(crate) fn check(&self, prefix: &str) -> Result<RatesChange, Failure> {
        let name = |f: &str| format!("{prefix}{f}");
        let bad = |f: &str, e: String| invalid_argument(&name(f), "invalid", e);
        Ok(RatesChange {
            cpu_max_pct: self
                .cpu_max_pct
                .map(|v| parse_cpu(&name("cpu_max_pct"), v))
                .transpose()
                .map_err(|e| bad("cpu_max_pct", e))?,
            io_read_bps_max: self
                .io_read_bps_max
                .map(|v| parse_io(&name("io_read_bps_max"), v))
                .transpose()
                .map_err(|e| bad("io_read_bps_max", e))?,
            io_write_bps_max: self
                .io_write_bps_max
                .map(|v| parse_io(&name("io_write_bps_max"), v))
                .transpose()
                .map_err(|e| bad("io_write_bps_max", e))?,
            heavy_hold_minutes: self
                .heavy_hold_minutes
                .map(|v| parse_hold(&name("heavy_hold_minutes"), v))
                .transpose()
                .map_err(|e| bad("heavy_hold_minutes", e))?,
        })
    }
}

/// `CrewResourcesGet`
pub(crate) async fn get(hub: &Hub) -> Result<Value, String> {
    let c = controllers(hub).await;
    Ok(json!({
        "defaults": server_defaults_json(hub),
        "applies": applies_json(&c),
        // What a crewmate with no setting anywhere gets for a heavy-queue job: minutes, `0` is no limit.
        "heavy_hold_minutes": {
            "value": resources::DEFAULT_HEAVY_HOLD_MINUTES,
            "source": Source::BuiltIn,
        },
    }))
}

/// `CrewResourcesSet`: change the server's defaults, tell the helper, audit each change.
pub(crate) async fn set(hub: &Hub, input: RatesIn, origin: &str) -> Result<Value, Failure> {
    approval::owner_only(origin, "change the server's limits")?;
    let RatesChange {
        cpu_max_pct: cpu,
        io_read_bps_max: read,
        io_write_bps_max: write,
        heavy_hold_minutes: hold,
    } = input.check("agent_")?;
    let (before, after) = hub
        .crew
        .store
        .update_server_resources(|r| {
            if let Some(v) = cpu {
                r.agent_cpu_max_pct = v;
            }
            if let Some(v) = read {
                r.agent_io_read_bps_max = v;
            }
            if let Some(v) = write {
                r.agent_io_write_bps_max = v;
            }
            if let Some(v) = hold {
                r.agent_heavy_hold_minutes = v;
            }
        })
        .map_err(|e| format!("resources: {e}"))?;
    for (field, from, to) in [
        (
            "agent_cpu_max_pct",
            json!(before.agent_cpu_max_pct),
            json!(after.agent_cpu_max_pct),
        ),
        (
            "agent_io_read_bps_max",
            json!(before.agent_io_read_bps_max),
            json!(after.agent_io_read_bps_max),
        ),
        (
            "agent_io_write_bps_max",
            json!(before.agent_io_write_bps_max),
            json!(after.agent_io_write_bps_max),
        ),
        (
            "agent_heavy_hold_minutes",
            json!(before.agent_heavy_hold_minutes),
            json!(after.agent_heavy_hold_minutes),
        ),
    ] {
        if from != to {
            hub.crew.audit.record(
                None,
                "config_changed",
                json!({"field": field, "from": from, "to": to}),
            );
        }
    }
    if before != after {
        // Every crewmate that inherits the server's number is rewritten, running agents included.
        super::super::memory_cap::apply_async(hub, None).await;
    }
    Ok(get(hub).await?)
}

/// `limits` of `crewmate_resources`: each number with the setting it came from.
fn limits_json(hub: &Hub, id: &str, eff: &Effective) -> Value {
    let mut v = json!({});
    if let Some(s) = eff.cpu_max_pct {
        v["cpu_max_pct"] = json!(s);
    }
    if let Some(s) = eff.io_read_bps_max {
        v["io_read_bps_max"] = json!(s);
    }
    if let Some(s) = eff.io_write_bps_max {
        v["io_write_bps_max"] = json!(s);
    }
    v["heavy_hold_minutes"] = json!(eff.heavy_hold_minutes);
    if let Some((value, source)) = super::super::memory_cap::own_cap(&hub.crew.store, id) {
        let source = match source {
            super::super::spawn::cgroup::CapSource::Crewmate => Source::Crewmate,
            super::super::spawn::cgroup::CapSource::Group => Source::Group,
            // The heavy budget is the server's, and `own_cap` is only ever an agent's cap.
            super::super::spawn::cgroup::CapSource::Server
            | super::super::spawn::cgroup::CapSource::Heavy => Source::Server,
        };
        v["memory_max"] = json!({"value": value, "source": source});
    }
    v
}

/// `now` of `crewmate_resources`: what the leaf has used since it was made.
#[cfg(unix)]
fn now_json(s: &LeafStats) -> Value {
    let share = if s.cpu_nr_periods > 0 {
        s.cpu_nr_throttled as f64 / s.cpu_nr_periods as f64
    } else {
        0.0
    };
    json!({
        "cpu_usage_s": s.cpu_usage_us as f64 / 1e6,
        "cpu_throttled_s": s.cpu_throttled_us as f64 / 1e6,
        "throttled_share": share,
        "memory_current": s.memory_current,
        "memory_peak": s.memory_peak,
        "oom_kills": s.oom_kills,
        "io": s.io.iter().map(|d| json!({"dev": d.dev, "read_bytes": d.rbytes, "write_bytes": d.wbytes})).collect::<Vec<_>>(),
    })
}

/// `CrewmateResources`
pub(crate) async fn crewmate(hub: &Hub, id: &str) -> Result<Value, String> {
    let store = &hub.crew.store;
    store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    let eff = resources::effective_of(store, id);
    let c = controllers(hub).await;
    let mut v = json!({"limits": limits_json(hub, id, &eff), "applies": applies_json(&c)});
    if let Some(minutes) = super::super::budget::limits(hub, id).wall_minutes_per_task {
        v["wall_minutes_per_task"] = json!(minutes);
    }
    #[cfg(unix)]
    if let Some(iso) = store.isolated(id)
        && let Some(setup) = store.isolation().cloned()
    {
        let user = iso.user;
        let stats = tokio::task::spawn_blocking(move || {
            super::super::spawn::client::Client::at(&setup.socket).leaf_stats(&user)
        })
        .await;
        if let Ok(Ok(s)) = stats {
            v["now"] = now_json(&s);
        }
    }
    Ok(v)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn the_report_says_throttled_share_as_periods_throttled_of_periods() {
        let s = LeafStats {
            cpu_usage_us: 2_500_000,
            cpu_nr_periods: 200,
            cpu_nr_throttled: 50,
            cpu_throttled_us: 1_000_000,
            memory_peak: 7,
            ..LeafStats::default()
        };
        let v = now_json(&s);
        assert_eq!(v["throttled_share"], 0.25);
        assert_eq!(v["cpu_usage_s"], 2.5);
        assert_eq!(v["cpu_throttled_s"], 1.0);
        // No period is no share, never a division by zero.
        assert_eq!(now_json(&LeafStats::default())["throttled_share"], 0.0);
    }
}
