//! `netns.json`: the slots and subordinate id ranges handed out, changed under a lock.

use super::*;

/// `netns.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetState {
    pub version: u32,
    /// Whether crewmates run in namespaces. Written by the install after its self-test; false (or no file) is the mode
    /// every server had before: the crewmate shares the host's loopback behind its `meta skuid` chain.
    pub enabled: bool,
    /// The block the `/30`s come from.
    pub prefix: String,
    /// Slot of every crewmate that has one. Freed when the crewmate is deleted.
    #[serde(default)]
    pub slots: BTreeMap<String, u32>,
    /// The range index (a block of [`SUBID_COUNT`] above [`SUBID_BASE`]) of every crewmate that was given one. Kept after the
    /// crewmate is deleted: an index is never given twice, so a later crewmate cannot own files or processes the earlier one
    /// left in a container.
    #[serde(default)]
    pub subid_ranges: BTreeMap<String, u32>,
    /// The next index no crewmate has had.
    #[serde(default)]
    pub subid_next: u32,
    /// The first id of the block the ranges are cut from, set by the admin (`atlas crew install --subid-base`); `None` is
    /// [`SUBID_BASE`], which is only given on a server whose accounts are all local ([`remote_accounts`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subid_base: Option<u32>,
}

impl Default for NetState {
    fn default() -> Self {
        Self {
            version: Self::VERSION,
            enabled: false,
            prefix: DEFAULT_PREFIX.to_string(),
            slots: BTreeMap::new(),
            subid_ranges: BTreeMap::new(),
            subid_next: 0,
            subid_base: None,
        }
    }
}

impl NetState {
    const VERSION: u32 = 1;

    /// The file at `path`: no file is the default (namespace mode off); a file that cannot be read is an error, never the
    /// default (an unreadable record must not quietly put every crewmate back on the host's loopback).
    pub fn load(path: &Path) -> io::Result<Self> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(e),
        };
        let state: Self = serde_json::from_str(&text).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: {e} (remove the file to turn namespaces off)",
                    path.display()
                ),
            )
        })?;
        if state.version != Self::VERSION {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{}: version {} is not one this service reads",
                    path.display(),
                    state.version
                ),
            ));
        }
        state.prefix().map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            )
        })?;
        // A base that is not one `--subid-base` could have set would wrap the ranges into ids of real users, or shift every block.
        if let Some(base) = state.subid_base {
            check_subid_base(base).map_err(|e| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{}: subid_base: {e}", path.display()),
                )
            })?;
        }
        // A range index outside the block would wrap into ids of real users: a corrupt or tampered file is refused, never read.
        if state.subid_next > state.subid_blocks()
            || state
                .subid_ranges
                .values()
                .any(|i| *i >= state.subid_blocks())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: a subuid range index is out of bounds", path.display()),
            ));
        }
        Ok(state)
    }

    /// Hold the file's lock (`netns.lock` beside it, `flock`) until the guard is dropped. Whoever reads the state, changes it and writes it
    /// back (the provisioning service for every crewmate, `crew install`'s `--net-setup`) takes it first, so two of them never
    /// write back an older address or range counter over the other's.
    pub fn lock(path: &Path) -> io::Result<NetLock> {
        use std::os::fd::AsRawFd;
        // A name of its own (the first build with a lock used `netns.json.lock`, created 0644): a crewmate that opened that one keeps a
        // descriptor of it across an update, and has nothing to do with this inode.
        let lock = path.with_extension("lock");
        // Root's alone: a crewmate that could open this file could hold the lock and freeze the provisioning service.
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        let file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .mode(0o600)
            .open(&lock)?;
        // On the descriptor, not the path: nothing can be swapped in between.
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        // SAFETY: flock on a descriptor this function owns.
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(NetLock(file))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut data = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        data.push(b'\n');
        atlas_core::fs::write_atomic(path, &data, atlas_core::fs::Mode::OwnerOnly)
    }

    pub fn prefix(&self) -> Result<Prefix, String> {
        Prefix::parse(&self.prefix)
    }

    /// The slot of `user`: the one it has, else the lowest free one.
    pub fn slot_for(&mut self, user: &str) -> Result<u32, String> {
        slug_of(user).map_err(|e| e.to_string())?;
        if let Some(s) = self.slots.get(user) {
            return Ok(*s);
        }
        let taken: std::collections::BTreeSet<u32> = self.slots.values().copied().collect();
        let max = self.prefix()?.slots();
        let slot = (0..max)
            .find(|s| !taken.contains(s))
            .ok_or_else(|| format!("all {max} addresses of {} are taken", self.prefix))?;
        self.slots.insert(user.to_string(), slot);
        Ok(slot)
    }

    /// Where `user` sits, if it has a slot.
    pub fn addr_of(&self, user: &str) -> Option<NetAddr> {
        let slot = *self.slots.get(user)?;
        let (gateway, peer) = self.prefix().ok()?.pair(slot)?;
        Some(NetAddr {
            gateway,
            peer,
            host_if: host_if(user).ok()?,
        })
    }

    /// The first id of the block the ranges are cut from.
    pub fn subid_base(&self) -> u32 {
        self.subid_base.unwrap_or(SUBID_BASE)
    }

    /// How many ranges fit between [`NetState::subid_base`] and 2^31.
    pub fn subid_blocks(&self) -> u32 {
        0x8000_0000u32.saturating_sub(self.subid_base()) / SUBID_COUNT
    }

    /// The subuid/subgid range of `user`: `(start, count)`, when it was given one.
    pub fn subids_of(&self, user: &str) -> Option<(u32, u32)> {
        let index = *self.subid_ranges.get(user)?;
        let start = index
            .checked_mul(SUBID_COUNT)
            .and_then(|o| self.subid_base().checked_add(o))?;
        (index < self.subid_blocks()).then_some((start, SUBID_COUNT))
    }

    /// The range of `user`: the one it has, else the next that no crewmate ever had and that overlaps none of `taken`: what
    /// `/etc/subuid` and `/etc/subgid` give to someone else, the ids of every local account and group, the id ranges a directory
    /// service maps ([`idmap_ranges`]). The foreign range of systemd is never given.
    pub fn subids_for(&mut self, user: &str, taken: &[(u32, u32)]) -> Result<(u32, u32), String> {
        slug_of(user).map_err(|e| e.to_string())?;
        let overlaps = |start: u32| {
            let end = start.saturating_add(SUBID_COUNT);
            taken
                .iter()
                .find(|(s, c)| *s < end && start < s.saturating_add(*c))
        };
        // The range it has is checked again every time: a root tool or the admin may have written an overlapping line since.
        if let Some((start, count)) = self.subids_of(user) {
            return match overlaps(start) {
                Some((s, c)) => Err(format!(
                    "the range {start}-{} of this crewmate overlaps {s}:{c} (/etc/subuid, /etc/subgid, an account or group of this machine, or an id range of its directory service)",
                    start.saturating_add(count) - 1
                )),
                None => Ok((start, count)),
            };
        }
        let (base, blocks) = (self.subid_base(), self.subid_blocks());
        let mut index = self.subid_next;
        while index < blocks {
            let Some(start) = index
                .checked_mul(SUBID_COUNT)
                .and_then(|o| base.checked_add(o))
            else {
                break;
            };
            index += 1;
            if overlaps(start).is_some() || FOREIGN_UIDS.contains(&start) {
                continue;
            }
            self.subid_ranges.insert(user.to_string(), index - 1);
            self.subid_next = index;
            return Ok((start, SUBID_COUNT));
        }
        Err(format!("all {blocks} subuid ranges are used"))
    }
}

/// Rewrite `path` without the `containers` switch of the build that offered containers (#1003 removed it): a state file that has it
/// is read and written back once, so a server that updates (which restarts the provisioning service) no longer carries
/// "containers on". Nothing to do for a file without it, or no file. `true` when it was rewritten.
pub fn drop_legacy_containers(path: &Path) -> io::Result<bool> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(false);
    };
    if !text.contains("\"containers\"") {
        return Ok(false);
    }
    let _lock = NetState::lock(path)?;
    let mut state = NetState::load(path)?;
    // No range of that build is owned by this one (see `legacy_subid_lines`): none is remembered.
    state.subid_ranges.clear();
    state.subid_next = 0;
    state.save(path)?;
    Ok(true)
}

/// The `name:start:count` lines of `/etc/subuid` or `/etc/subgid` that a crewmate user (`atlas-cm-<12 hex>`) has outside the block
/// of [`SUBID_BASE`] up to 2^31: what the build that offered containers wrote, from 600 000 up, one block per slot.
pub fn legacy_subid_lines(text: &str, base: u32) -> Vec<(String, u32, u32)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let (name, start, count) = (f.next()?, f.next()?, f.next()?);
            slug_of(name).ok()?;
            let (start, count): (u32, u32) =
                (start.trim().parse().ok()?, count.trim().parse().ok()?);
            let inside =
                start >= base && start.checked_add(count).is_some_and(|e| e <= 0x8000_0000);
            (!inside).then(|| (name.to_string(), start, count))
        })
        .collect()
}

/// The lock of [`NetState::lock`]: released when dropped.
#[derive(Debug)]
pub struct NetLock(#[allow(dead_code)] std::fs::File);

/// Whether the server runs crewmates in namespaces, as the spawn helper asks it for every spawn. Unreadable counts as on
/// when a file is there at all: a helper that cannot tell must not start a crewmate on the host's loopback.
pub fn enabled_in(path: &Path) -> io::Result<bool> {
    match NetState::load(path) {
        Ok(s) => Ok(s.enabled),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

    // A server that ran the build that offered containers has `"containers": true` in its state: it is ignored, and the next
    // write drops it (the old build's switch is gone, nothing reads it).
    // `crew update` restarts the provisioning service: a legacy "containers on" is gone from the file after that.
    // N6: a crewmate that could open the lock file could hold it and freeze the provisioning service.
    #[test]
    fn the_lock_file_is_root_only_and_an_older_world_readable_one_is_tightened() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        let lock = dir.path().join("netns.lock");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        drop(NetState::lock(&path).unwrap());
        assert_eq!(mode(&lock), 0o600);
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o644)).unwrap();
        drop(NetState::lock(&path).unwrap());
        assert_eq!(mode(&lock), 0o600);
    }

    #[test]
    fn only_a_crewmates_ranges_outside_the_block_are_legacy() {
        let inside = SUBID_BASE;
        let text = format!(
            "alice:100000:65536\natlas-cm-aaaaaaaaaaaa:600000:65536\natlas-cm-bbbbbbbbbbbb:{inside}:65536\natlas-cm-cccccccccccc:{}:65536\nbroken\n",
            0x8000_0000u32 - 10
        );
        assert_eq!(
            legacy_subid_lines(&text, SUBID_BASE),
            vec![
                ("atlas-cm-aaaaaaaaaaaa".to_string(), 600_000, 65_536),
                (
                    "atlas-cm-cccccccccccc".to_string(),
                    0x8000_0000 - 10,
                    65_536
                ),
            ]
        );
    }

    #[test]
    fn the_legacy_containers_switch_is_dropped_from_the_state_file_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        assert!(!drop_legacy_containers(&path).unwrap(), "no file: nothing");
        std::fs::write(
            &path,
            r#"{"version":1,"enabled":true,"prefix":"198.18.0.0/15","slots":{"atlas-cm-aaaaaaaaaaaa":3},"containers":true}"#,
        )
        .unwrap();
        assert!(drop_legacy_containers(&path).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("containers"), "{text}");
        assert_eq!(
            NetState::load(&path).unwrap().slots.len(),
            1,
            "the slots stay"
        );
        assert!(!drop_legacy_containers(&path).unwrap(), "once");
    }

    #[test]
    fn a_legacy_state_file_with_containers_on_is_read_and_rewritten_without_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        std::fs::write(
            &path,
            r#"{"version":1,"enabled":true,"prefix":"198.18.0.0/15","slots":{},"containers":true}"#,
        )
        .unwrap();
        let s = NetState::load(&path).unwrap();
        assert!(s.enabled);
        s.save(&path).unwrap();
        assert!(
            !std::fs::read_to_string(&path)
                .unwrap()
                .contains("containers")
        );
    }

    // N4: an index from a corrupt or tampered file would wrap into the ids of real users.
    #[test]
    fn a_range_index_outside_the_block_is_refused_when_the_file_is_read_and_never_wraps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        let mut s = NetState::default();
        let u = user('a');
        s.subid_ranges.insert(u.clone(), SUBID_RANGES);
        s.save(&path).unwrap();
        assert!(NetState::load(&path).is_err());
        s.subid_ranges.insert(u.clone(), u32::MAX / 2);
        assert_eq!(s.subids_of(&u), None, "a huge index is no range");
        s.subid_ranges.insert(u.clone(), SUBID_RANGES - 1);
        s.subid_next = SUBID_RANGES + 1;
        s.save(&path).unwrap();
        assert!(NetState::load(&path).is_err(), "a counter past the block");
        s.subid_next = SUBID_RANGES;
        s.save(&path).unwrap();
        let ok = NetState::load(&path).unwrap();
        let (start, count) = ok.subids_of(&u).unwrap();
        assert_eq!(
            start as u64 + count as u64,
            0x8000_0000,
            "the last block ends at 2^31"
        );
    }

    // F3: the ids of the machine's accounts and groups, and the ranges a directory service maps, are `taken`; systemd's foreign
    // range is never given.
    #[test]
    fn a_block_with_an_account_or_in_a_mapped_range_is_skipped_and_systemds_foreign_range_is_never_given()
     {
        let mut s = NetState::default();
        let (a, b) = (user('a'), user('b'));
        // A local user of the first block, found by reading the files (not by sampling): any id of the block counts.
        let passwd = format!("alice:x:{}:{}::/home/alice:/bin/sh\n", SUBID_BASE + 7, 100);
        let taken = account_ids(&passwd, "");
        let (start, _) = s.subids_for(&a, &taken).unwrap();
        assert_eq!(
            start,
            SUBID_BASE + SUBID_COUNT,
            "the first block holds an account"
        );
        // A group's gid too.
        let taken = account_ids("", &format!("staff:x:{}:\n", start + 65_535));
        let mut s2 = NetState {
            subid_next: 1,
            ..NetState::default()
        };
        assert_eq!(
            s2.subids_for(&b, &taken).unwrap().0,
            SUBID_BASE + 2 * SUBID_COUNT
        );
        // The foreign range is skipped even when nothing resolves in it.
        let mut s3 = NetState {
            subid_next: (FOREIGN_UIDS.start - SUBID_BASE) / SUBID_COUNT,
            ..NetState::default()
        };
        let (start, _) = s3.subids_for(&b, &[]).unwrap();
        assert_eq!(start, FOREIGN_UIDS.end, "the block after systemd's");
    }

    // N1: a stored base that `--subid-base` could not have set is refused when the file is read, and a hand-made one never wraps.
    #[test]
    fn a_stored_subid_base_that_could_wrap_or_shift_the_blocks_is_refused_at_load() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("netns.json");
        let with = |base: u32| {
            let s = NetState {
                subid_base: Some(base),
                ..NetState::default()
            };
            std::fs::write(&path, serde_json::to_string(&s).unwrap()).unwrap();
            NetState::load(&path)
        };
        for bad in [0x9000_0000, 0x8000_0000, 0x7000_0001, 0, 0xFFFF_0000] {
            let e = with(bad).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{bad:#x}");
            assert!(e.to_string().contains("subid_base"), "{bad:#x}: {e}");
        }
        assert_eq!(with(0x6000_0000).unwrap().subid_base(), 0x6000_0000);
        // Even a state built in memory with such a base never gives a wrapped id.
        let mut s = NetState {
            subid_base: Some(0xFFFF_0000),
            ..NetState::default()
        };
        assert_eq!(s.subid_blocks(), 0);
        assert!(s.subids_for(&user('a'), &[]).is_err());
    }

    // The admin's base: valid ones only, and the legacy purge treats ranges inside it as ours.
    #[test]
    fn an_admin_base_is_a_multiple_of_the_range_width_below_2_31_and_moves_the_block() {
        assert!(check_subid_base(0x6000_0000).is_ok());
        for bad in [0x6000_0001, 0, 0x7FFF_8000, 0x8000_0000, 65_536] {
            assert!(check_subid_base(bad).is_err(), "{bad:#x}");
        }
        let mut s = NetState {
            subid_base: Some(0x6000_0000),
            ..NetState::default()
        };
        let (start, _) = s.subids_for(&user('a'), &[]).unwrap();
        assert_eq!(start, 0x6000_0000);
        assert_eq!(s.subids_of(&user('a')), Some((0x6000_0000, SUBID_COUNT)));
        let text = format!("{}:{}:65536\n", user('a'), 0x6000_0000u32);
        assert!(legacy_subid_lines(&text, 0x6000_0000).is_empty());
        assert_eq!(legacy_subid_lines(&text, SUBID_BASE).len(), 1);
    }

    // N2: a range a crewmate already has is checked again at every request.
    #[test]
    fn a_range_that_someone_else_now_overlaps_is_refused_naming_the_colliding_line() {
        let mut s = NetState::default();
        let a = user('a');
        let (start, _) = s.subids_for(&a, &[]).unwrap();
        let e = s.subids_for(&a, &[(start + 10, 5)]).unwrap_err();
        assert!(
            e.contains("overlaps") && e.contains(&format!("{}:5", start + 10)),
            "{e}"
        );
        assert_eq!(s.subids_for(&a, &[(start + 65_536, 5)]).unwrap().0, start);
    }

    // N3: two writers (the provisioning service and the install) never write an older state over the other's.
    #[test]
    fn concurrent_read_change_write_cycles_under_the_lock_lose_no_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::sync::Arc::new(dir.path().join("netns.json"));
        NetState::default().save(&path).unwrap();
        let threads: Vec<_> = (0..8u8)
            .map(|n| {
                let path = path.clone();
                std::thread::spawn(move || {
                    for k in 0..10u8 {
                        let _l = NetState::lock(&path).unwrap();
                        let mut s = NetState::load(&path).unwrap();
                        let u = format!("atlas-cm-{n:02x}{k:02x}00000000");
                        // (a read-modify-write with a pause in the middle, where an unlocked writer would lose the other's slot)
                        s.slot_for(&u).unwrap();
                        std::thread::sleep(std::time::Duration::from_millis(1));
                        s.save(&path).unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(NetState::load(&path).unwrap().slots.len(), 80);
    }

    #[test]
    fn slots_are_unique_stable_and_reused_after_a_crewmate_is_gone() {
        let mut s = NetState::default();
        let (a, b, c) = (user('a'), user('b'), user('c'));
        assert_eq!(s.slot_for(&a), Ok(0));
        assert_eq!(s.slot_for(&b), Ok(1));
        assert_eq!(s.slot_for(&a), Ok(0), "asking again changes nothing");
        s.slots.remove(&a);
        assert_eq!(s.slot_for(&c), Ok(0), "the lowest free slot comes back");
        assert!(s.slot_for("root").is_err() && s.slot_for("atlas-cm-xyz").is_err());
        let addr = s.addr_of(&b).unwrap();
        assert_eq!(addr.host_if, "vh-bbbbbbbbbbbb");
        assert_eq!(addr.host_if.len(), 15, "the longest name Linux takes");
        assert_eq!(addr.gateway.to_string(), "198.18.0.5");
        assert_eq!(
            s.subids_of(&b),
            None,
            "a crewmate with no containers has no range"
        );
    }

    #[test]
    fn subuid_ranges_start_above_every_distribution_maximum_and_are_never_given_twice() {
        let mut s = NetState::default();
        let (a, b, c) = (user('a'), user('b'), user('c'));
        let first = s.subids_for(&a, &[]).unwrap();
        assert!(
            first.0 > 600_100_000 && first.0 < 0x8000_0000,
            "above SUB_UID_MAX: {first:?}"
        );
        assert_eq!(
            s.subids_for(&a, &[]).unwrap(),
            first,
            "asking again changes nothing"
        );
        let second = s.subids_for(&b, &[]).unwrap();
        assert_eq!(second.0, first.0 + SUBID_COUNT);
        // The crewmate is deleted (its slot is freed): its range is not handed to the next one.
        s.slots.remove(&a);
        let third = s.subids_for(&c, &[]).unwrap();
        assert_eq!(third.0, second.0 + SUBID_COUNT, "the first range came back");
        // The state keeps the counter across a reload.
        let reloaded: NetState = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(reloaded.subid_next, 3);
    }

    #[test]
    fn a_range_that_overlaps_one_in_etc_subuid_is_skipped_and_the_users_own_lines_are_not_taken() {
        let mut s = NetState::default();
        let a = user('a');
        let etc = format!(
            "alice:100000:65536\n{a}:{SUBID_BASE}:{SUBID_COUNT}\nbob:{}:10\nnot a line\n",
            SUBID_BASE + 5
        );
        let taken = subid_ranges_of(&etc, &a);
        assert_eq!(taken, vec![(100_000, 65_536), (SUBID_BASE + 5, 10)]);
        // bob's 10 ids fall inside the first block: the crewmate gets the next one.
        assert_eq!(
            s.subids_for(&a, &taken).unwrap().0,
            SUBID_BASE + SUBID_COUNT
        );
        assert!(has_subid_range(&etc, &a, SUBID_BASE, SUBID_COUNT));
        assert!(!has_subid_range(&etc, &a, SUBID_BASE + 1, SUBID_COUNT));
    }

    #[test]
    fn a_full_block_says_so_instead_of_reusing_an_address() {
        let mut s = NetState {
            prefix: "10.9.0.0/26".into(),
            ..Default::default()
        };
        for i in 0..16u32 {
            s.slots.insert(format!("atlas-cm-{i:012x}"), i);
        }
        let err = s.slot_for(&user('f')).unwrap_err();
        assert!(err.contains("all 16"), "{err}");
    }

    #[test]
    fn the_state_file_is_owner_only_survives_a_reload_and_a_bad_one_is_not_the_default() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("netns.json");
        assert_eq!(
            NetState::load(&path).unwrap(),
            NetState::default(),
            "no file: namespaces off"
        );
        assert!(!enabled_in(&path).unwrap());
        let mut s = NetState {
            enabled: true,
            ..Default::default()
        };
        s.slot_for(&user('a')).unwrap();
        s.save(&path).unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(NetState::load(&path).unwrap(), s);
        assert!(enabled_in(&path).unwrap());
        std::fs::write(&path, "{not json").unwrap();
        assert!(NetState::load(&path).is_err());
        assert!(
            enabled_in(&path).is_err(),
            "a file that cannot be read never means 'off'"
        );
    }
}
