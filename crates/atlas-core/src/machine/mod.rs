//! The machine as every surface reports it: the desktop Machine view ([`view`]), `atlas machine status|why` and the
//! MCP tool `atlas_machine_why` (#1459).

use serde::Serialize;

use crate::heavy;
use crate::hygiene::Registry;
use crate::sys::{self, PressureLevel};

pub mod episode;
pub mod incidents;
pub mod outside;
pub mod recorder;
pub mod sample;
pub mod view;
pub mod why;

/// Outside-Atlas apps listed by name; the lighter ones are summed in one group, so nothing is left out.
const TOP_APPS: usize = 20;
/// Free memory under this percent is short, whatever the OS calls the pressure.
const LOW_MEMORY_PCT: u8 = 10;

/// The 1, 5 and 15 minute load averages.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Load {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Disk {
    pub free_bytes: u64,
    pub total_bytes: u64,
}

/// What the computer as a whole says. A signal this OS does not have is `null`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Facts {
    /// Unix milliseconds.
    pub at: u64,
    pub cores: usize,
    pub load: Option<Load>,
    pub mem_available_pct: Option<u8>,
    pub mem_total_bytes: Option<u64>,
    pub pressure: Option<PressureLevel>,
    pub swap_used_bytes: Option<u64>,
    /// The volume of the home folder.
    pub disk: Option<Disk>,
}

impl Facts {
    pub fn read() -> Self {
        Self {
            at: heavy::now_ms(),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
            load: sys::load_avg().map(|(one, five, fifteen)| Load { one, five, fifteen }),
            mem_available_pct: sys::mem_available_pct(),
            mem_total_bytes: sys::mem_total_bytes(),
            pressure: sys::mem_level(),
            swap_used_bytes: sys::swap_used_bytes(),
            disk: dirs::home_dir().and_then(|h| sys::disk_space(&h)).map(
                |(free_bytes, total_bytes)| Disk {
                    free_bytes,
                    total_bytes,
                },
            ),
        }
    }

    /// What a person would say the computer is short of. Not the heavy queue's gate, which holds jobs long before.
    pub fn short_of(&self) -> Option<Short> {
        let pressed = self.pressure.is_some_and(|p| p != PressureLevel::Ok);
        if pressed || self.mem_available_pct.is_some_and(|p| p < LOW_MEMORY_PCT) {
            return Some(Short::Memory);
        }
        let load = self.load.as_ref()?;
        (heavy::gate_load((load.one, load.five, load.fifteen)) > self.cores as f64)
            .then_some(Short::Load)
    }
}

impl Facts {
    /// The load a verdict is judged on: the lower of the 1 and 5-minute ones.
    pub fn judged_load(&self) -> Option<f64> {
        let load = self.load.as_ref()?;
        Some(heavy::gate_load((load.one, load.five, load.fifteen)))
    }

    /// Between calm and overloaded: at the load where the heavy queue starts to hold jobs, with nothing short.
    pub fn busy(&self) -> bool {
        let gate = self.cores as f64 * heavy::LOAD_PER_CORE;
        self.short_of().is_none() && self.judged_load().is_some_and(|l| l >= gate)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Short {
    Memory,
    /// More work than cores.
    Load,
}

#[derive(Debug, Serialize)]
pub struct Status {
    #[serde(flatten)]
    pub facts: Facts,
    pub heavy: heavy::Status,
}

pub fn status() -> Status {
    Status {
        facts: Facts::read(),
        heavy: heavy::Dir::default_dir().status(heavy::slots()),
    }
}

#[derive(Debug, Serialize)]
pub struct Why {
    #[serde(flatten)]
    pub facts: Facts,
    pub total: why::Total,
    /// Heaviest memory first; together they are the total.
    pub groups: Vec<why::Group>,
    /// Test suites and builds running without a slot of the heavy queue.
    pub outside_queue: Vec<outside::Outside>,
}

pub fn why() -> Why {
    let registry = Registry::open();
    let samples = sample::samples();
    let holders: Vec<u32> = heavy::Dir::default_dir()
        .status(heavy::slots())
        .running
        .iter()
        .map(|e| e.job.pid)
        .collect();
    let home = dirs::home_dir();
    let outside_queue = outside::outside(
        &samples,
        &holders,
        // The home folder and what holds it are no project.
        &|pid| {
            crate::procs::cwd(pid).filter(|f| !home.as_deref().is_some_and(|h| h.starts_with(f)))
        },
        &|f| crate::project_root::resolve(f),
        &|f| std::fs::read_to_string(f).ok(),
        heavy::now_ms() / 1000,
    );
    let (total, groups) = why::groups(
        &samples,
        &registry.roots(),
        &registry.members(),
        &registry.dirs(),
    );
    Why {
        facts: Facts::read(),
        total,
        groups: why::fold(groups, TOP_APPS),
        outside_queue,
    }
}

#[cfg(test)]
mod busy_tests {
    use super::*;

    // Regression: the drawer said "All good … processor to spare" beside "Processor 11.0 of 12 cores".
    #[test]
    fn a_processor_at_the_queue_gate_is_busy_before_it_is_overloaded() {
        let at = |one: f64, five: f64| Facts {
            at: 0,
            cores: 12,
            load: Some(Load {
                one,
                five,
                fifteen: 1.0,
            }),
            mem_available_pct: Some(60),
            mem_total_bytes: None,
            pressure: None,
            swap_used_bytes: None,
            disk: None,
        };
        let of = |f: Facts| (f.busy(), f.short_of());
        assert_eq!(of(at(11.0, 11.0)), (true, None));
        assert_eq!(of(at(9.0, 9.0)), (true, None));
        assert_eq!(of(at(8.9, 11.0)), (false, None));
        assert_eq!(of(at(13.0, 13.0)), (false, Some(Short::Load)));
    }
}
