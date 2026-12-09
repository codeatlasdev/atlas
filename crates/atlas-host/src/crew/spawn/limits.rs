//! CPU and disk limits of a crewmate's cgroup leaf (#710, R13), and what is read back from it.
//!
//! Every crewmate's leaf keeps the kernel's default `cpu.weight`, so under contention each gets the same share
//! with no configuration. A hard cap is the owner's choice: `cpu.max` (percent of one core) and `io.max` (bytes per
//! second, per direction, on the one disk `/var/lib/atlas-cm` is on). Weights for disk are not used: they only work
//! with the BFQ scheduler or `io.cost`, and most cloud disks run neither.
//!
//! The values, the lines written to the cgroup files, the parsing of what the kernel reports and the choice of the
//! disk are pure and compile everywhere; the file work is in `cgroup.rs` (Linux only).

use std::path::Path;

use serde::{Deserialize, Serialize};

/// The CFS period `cpu.max` is written with: the kernel's own default (100 ms).
pub const CPU_PERIOD_US: u64 = 100_000;
/// The smallest CPU cap (percent of one core): below it an agent cannot even start its CLI.
pub const MIN_CPU_PCT: u32 = 10;
/// The smallest disk cap, bytes per second: below it `git` cannot check out anything.
pub const MIN_IO_BPS: u64 = 1 << 20;

/// What one leaf may use besides memory. A field that is `None` is no cap.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Percent of one core (100 is one core, 250 two and a half).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_max_pct: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io_read_bps_max: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub io_write_bps_max: Option<u64>,
}

impl Limits {
    /// The value to write in `cpu.max` (`max 100000` is no cap).
    pub fn cpu_max_line(&self) -> String {
        match self.cpu_max_pct {
            Some(p) => format!("{} {CPU_PERIOD_US}", u64::from(p) * CPU_PERIOD_US / 100),
            None => format!("max {CPU_PERIOD_US}"),
        }
    }

    /// The value to write in `io.max` for the disk `dev` (`8:0`): a cap left out is written `max`, which removes it.
    pub fn io_max_line(&self, dev: &str) -> String {
        let n = |v: Option<u64>| v.map_or_else(|| "max".to_string(), |b| b.to_string());
        format!(
            "{dev} rbps={} wbps={}",
            n(self.io_read_bps_max),
            n(self.io_write_bps_max)
        )
    }
}

/// Whether one controller applies, and why not.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Control {
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The disk `io.max` is written for (`8:0`), when it applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
}

impl Control {
    pub fn off(reason: impl Into<String>) -> Self {
        Self {
            available: false,
            reason: Some(reason.into()),
            device: None,
        }
    }

    pub fn on(device: Option<String>) -> Self {
        Self {
            available: true,
            reason: None,
            device,
        }
    }
}

/// What the helper can apply on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Controllers {
    pub cpu: Control,
    pub io: Control,
}

impl Controllers {
    pub fn off(reason: impl Into<String>) -> Self {
        let reason = reason.into();
        Self {
            cpu: Control::off(reason.clone()),
            io: Control::off(reason),
        }
    }
}

/// Why a controller is missing from the helper's unit.
pub fn not_delegated(controller: &str) -> String {
    format!(
        "the {controller} controller is not delegated to the spawn helper's unit: run atlas crew install again"
    )
}

/// Disk counters of one device in a leaf's `io.stat`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IoStat {
    pub dev: String,
    pub rbytes: u64,
    pub wbytes: u64,
}

/// What a leaf has used: the counters of its cgroup files, since the leaf was made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeafStats {
    pub cpu_usage_us: u64,
    pub cpu_nr_periods: u64,
    pub cpu_nr_throttled: u64,
    pub cpu_throttled_us: u64,
    pub memory_current: u64,
    /// `memory.peak` (Linux 5.19 and later); 0 on a kernel without it.
    pub memory_peak: u64,
    pub oom_kills: u64,
    pub io: Vec<IoStat>,
}

impl LeafStats {
    /// From the text of `cpu.stat`, `memory.current`, `memory.peak`, `memory.events` and `io.stat` (a file that is
    /// missing is empty text).
    pub fn parse(
        cpu_stat: &str,
        memory_current: &str,
        memory_peak: &str,
        memory_events: &str,
        io_stat: &str,
    ) -> Self {
        let c = |k| super::cgroup::counter(cpu_stat, k).unwrap_or(0);
        Self {
            cpu_usage_us: c("usage_usec"),
            cpu_nr_periods: c("nr_periods"),
            cpu_nr_throttled: c("nr_throttled"),
            cpu_throttled_us: c("throttled_usec"),
            memory_current: memory_current.trim().parse().unwrap_or(0),
            memory_peak: memory_peak.trim().parse().unwrap_or(0),
            oom_kills: super::cgroup::counter(memory_events, "oom_kill").unwrap_or(0),
            io: io_stat
                .lines()
                .filter_map(|l| {
                    let mut it = l.split_whitespace();
                    let dev = it.next()?.to_string();
                    let key = |k: &str| {
                        l.split_whitespace()
                            .find_map(|w| w.strip_prefix(k))
                            .and_then(|v| v.parse().ok())
                            .unwrap_or(0)
                    };
                    Some(IoStat {
                        dev,
                        rbytes: key("rbytes="),
                        wbytes: key("wbytes="),
                    })
                })
                .collect(),
        }
    }
}

/// The disk `io.max` is written for, from the device number (`st_dev`) of the filesystem the crewmates' files are on,
/// read through `sysfs_dev_block` (`/sys/dev/block`): the whole disk when the device is a partition (the kernel refuses
/// `io.max` on a partition), a device-mapper or md device as it is (it has its own queue). Anything that is not exactly
/// one block device (Btrfs or ZFS over several devices, an overlay, tmpfs, a network filesystem) has no entry there and
/// is refused with the reason.
pub fn io_device_of(sysfs_dev_block: &Path, major: u32, minor: u32) -> Result<String, String> {
    let dir = sysfs_dev_block.join(format!("{major}:{minor}"));
    if !dir.exists() {
        return Err(format!(
            "the crew's files are not on one block device (device {major}:{minor}): disk limits need a plain disk, a partition, LVM or RAID"
        ));
    }
    if dir.join("partition").exists() {
        // The partition's directory is inside its disk's: `.../block/sda/sda1`.
        let parent = std::fs::canonicalize(&dir)
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .ok_or_else(|| format!("cannot find the disk of device {major}:{minor}"))?;
        let dev = std::fs::read_to_string(parent.join("dev"))
            .map_err(|e| format!("cannot read {}: {e}", parent.join("dev").display()))?;
        return Ok(dev.trim().to_string());
    }
    Ok(format!("{major}:{minor}"))
}

/// [`io_device_of`] for the filesystem `path` is on (`/sys/dev/block`).
#[cfg(unix)]
pub fn io_device_for_path(path: &Path) -> Result<String, String> {
    use std::os::unix::fs::MetadataExt;
    let dev = std::fs::metadata(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?
        .dev();
    let (major, minor) = major_minor(dev);
    io_device_of(Path::new("/sys/dev/block"), major, minor)
}

/// The major and minor of a device number as the kernel numbers them (`dev_t`: 12 bits of major, 20 of minor, the rest
/// spilling as `glibc` lays it out).
pub fn major_minor(dev: u64) -> (u32, u32) {
    let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & !0xfff);
    let minor = (dev & 0xff) | ((dev >> 12) & !0xff);
    (major as u32, minor as u32)
}

/// One flock held on a file, from `/proc/locks`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flock {
    pub pid: u32,
    pub major: u32,
    pub minor: u32,
    pub inode: u64,
}

/// The flocks held (not the ones waited for) in the text of `/proc/locks`:
/// `1: FLOCK  ADVISORY  WRITE 4242 08:01:131102 0 EOF`.
pub fn flocks(proc_locks: &str) -> Vec<Flock> {
    proc_locks
        .lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            // A waiter has `->` after the number.
            if w.get(1) == Some(&"->") || w.get(1) != Some(&"FLOCK") {
                return None;
            }
            let pid: u32 = w.get(4)?.parse().ok()?;
            let mut dev = w.get(5)?.split(':');
            let major = u32::from_str_radix(dev.next()?, 16).ok()?;
            let minor = u32::from_str_radix(dev.next()?, 16).ok()?;
            let inode: u64 = dev.next()?.parse().ok()?;
            Some(Flock {
                pid,
                major,
                minor,
                inode,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cpu_cap_is_percent_of_one_core_in_a_100ms_period() {
        let l = |p| Limits {
            cpu_max_pct: p,
            ..Limits::default()
        };
        assert_eq!(l(Some(100)).cpu_max_line(), "100000 100000");
        assert_eq!(l(Some(250)).cpu_max_line(), "250000 100000");
        assert_eq!(l(Some(10)).cpu_max_line(), "10000 100000");
        // No cap writes the kernel's own "no limit", so removing a cap rewrites the file.
        assert_eq!(l(None).cpu_max_line(), "max 100000");
    }

    #[test]
    fn a_disk_cap_names_the_device_and_each_direction_apart() {
        let l = Limits {
            io_read_bps_max: Some(50 << 20),
            io_write_bps_max: None,
            ..Limits::default()
        };
        assert_eq!(l.io_max_line("8:0"), "8:0 rbps=52428800 wbps=max");
        assert_eq!(
            Limits::default().io_max_line("259:0"),
            "259:0 rbps=max wbps=max"
        );
    }

    #[test]
    fn the_leaf_report_reads_what_the_kernel_counts() {
        let cpu = "usage_usec 5000000\nuser_usec 4000000\nsystem_usec 1000000\nnr_periods 120\nnr_throttled 30\nthrottled_usec 2500000\n";
        let io =
            "8:0 rbytes=1024 wbytes=4096 rios=3 wios=9 dbytes=0 dios=0\n259:0 rbytes=7 wbytes=8\n";
        let s = LeafStats::parse(
            cpu,
            "1048576\n",
            "2097152\n",
            "low 0\nmax 0\noom_kill 2\n",
            io,
        );
        assert_eq!(s.cpu_usage_us, 5_000_000);
        assert_eq!((s.cpu_nr_periods, s.cpu_nr_throttled), (120, 30));
        assert_eq!(s.cpu_throttled_us, 2_500_000);
        assert_eq!((s.memory_current, s.memory_peak), (1 << 20, 2 << 20));
        assert_eq!(s.oom_kills, 2);
        assert_eq!(
            s.io,
            vec![
                IoStat {
                    dev: "8:0".into(),
                    rbytes: 1024,
                    wbytes: 4096
                },
                IoStat {
                    dev: "259:0".into(),
                    rbytes: 7,
                    wbytes: 8
                },
            ]
        );
        // A kernel without `memory.peak` or a leaf without the cpu controller: zeros, never an error.
        assert_eq!(
            LeafStats::parse("usage_usec 9\n", "", "", "", ""),
            LeafStats {
                cpu_usage_us: 9,
                ..LeafStats::default()
            }
        );
    }

    #[test]
    fn device_numbers_split_the_way_the_kernel_does() {
        // 8:1 (sda1), 259:0 (nvme0n1), 253:2 (dm-2) and a minor past 255.
        assert_eq!(major_minor((8 << 8) | 1), (8, 1));
        assert_eq!(major_minor((259 << 8) | 0), (259, 0));
        assert_eq!(major_minor((253 << 8) | 2), (253, 2));
        assert_eq!(major_minor((8 << 8) | 0x10 | (0x1 << 20)), (8, 0x110));
    }

    #[test]
    fn flocks_are_the_held_ones_and_only_flock_class() {
        let text = "\
1: FLOCK  ADVISORY  WRITE 4242 08:01:131102 0 EOF
2: -> FLOCK  ADVISORY  WRITE 4300 08:01:131102 0 EOF
3: POSIX  ADVISORY  WRITE 99 08:01:7 0 EOF
4: OFDLCK ADVISORY  READ  77 fd:00:15 0 EOF
5: FLOCK  ADVISORY  WRITE 5 fd:00:15 0 EOF
";
        assert_eq!(
            flocks(text),
            vec![
                Flock {
                    pid: 4242,
                    major: 8,
                    minor: 1,
                    inode: 131102
                },
                Flock {
                    pid: 5,
                    major: 0xfd,
                    minor: 0,
                    inode: 15
                },
            ]
        );
    }

    // `/sys/dev/block/<maj>:<min>` is a link into the device's own directory, and a partition's directory is inside its
    // disk's: the scratch tree below has the same shape.
    #[cfg(unix)]
    fn sysfs(t: &Path) -> std::path::PathBuf {
        let block = t.join("devices/block");
        let dev_block = t.join("dev/block");
        std::fs::create_dir_all(&dev_block).unwrap();
        for (disk, part) in [
            ("sda", Some("sda1")),
            ("nvme0n1", Some("nvme0n1p2")),
            ("dm-0", None),
        ] {
            let d = block.join(disk);
            std::fs::create_dir_all(&d).unwrap();
            let (maj, min) = match disk {
                "sda" => (8, 0),
                "nvme0n1" => (259, 0),
                _ => (253, 0),
            };
            std::fs::write(d.join("dev"), format!("{maj}:{min}\n")).unwrap();
            std::os::unix::fs::symlink(&d, dev_block.join(format!("{maj}:{min}"))).unwrap();
            if let Some(p) = part {
                let pd = d.join(p);
                std::fs::create_dir_all(&pd).unwrap();
                std::fs::write(pd.join("partition"), "1\n").unwrap();
                let pmin = if disk == "sda" { 1 } else { 2 };
                std::fs::write(pd.join("dev"), format!("{maj}:{pmin}\n")).unwrap();
                std::os::unix::fs::symlink(&pd, dev_block.join(format!("{maj}:{pmin}"))).unwrap();
            }
        }
        dev_block
    }

    #[cfg(unix)]
    #[test]
    fn the_disk_of_a_path_is_its_whole_disk_a_dm_device_or_nothing() {
        let t = tempfile::tempdir().unwrap();
        let root = sysfs(t.path());
        // A partition limits through its disk, a plain disk and an LVM or RAID device as they are.
        assert_eq!(io_device_of(&root, 8, 1).as_deref(), Ok("8:0"));
        assert_eq!(io_device_of(&root, 259, 2).as_deref(), Ok("259:0"));
        assert_eq!(io_device_of(&root, 8, 0).as_deref(), Ok("8:0"));
        assert_eq!(io_device_of(&root, 253, 0).as_deref(), Ok("253:0"));
        // Btrfs over several devices, an overlay, tmpfs: an anonymous device with no block entry.
        let e = io_device_of(&root, 0, 44).unwrap_err();
        assert!(e.contains("not on one block device"), "{e}");
    }
}
