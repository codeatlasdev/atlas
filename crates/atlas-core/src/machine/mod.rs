//! The machine as every surface reports it: the desktop Machine view ([`view`]), `atlas machine status|why` and the
//! MCP tool `atlas_machine_why` (#1459).

use serde::Serialize;

use crate::heavy::{self, Gates, Hold, Readings};
use crate::hygiene::Registry;
use crate::sys::{self, PressureLevel};

pub mod incidents;
pub mod sample;
pub mod view;
pub mod why;

/// Outside-Atlas apps listed by name; the lighter ones are summed in one group, so nothing is left out.
const TOP_APPS: usize = 20;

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

    /// What the computer is short of, by the thresholds a heavy job waits on.
    pub fn short_of(&self) -> Option<Hold> {
        let load = self
            .load
            .as_ref()
            .map(|l| heavy::gate_load((l.one, l.five, l.fifteen)));
        Gates::from_env().hold(&Readings {
            load,
            free_pct: self.mem_available_pct,
            level: self.pressure,
            ..Readings::default()
        })
    }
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
}

pub fn why() -> Why {
    let registry = Registry::open();
    let (total, groups) = why::groups(
        &sample::samples(),
        &registry.roots(),
        &registry.members(),
        &registry.dirs(),
    );
    Why {
        facts: Facts::read(),
        total,
        groups: why::fold(groups, TOP_APPS),
    }
}
