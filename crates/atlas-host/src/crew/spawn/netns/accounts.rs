//! The ids other accounts of this machine hold, so no range is given over one.

use super::*;

/// The sources `nsswitch.conf` names for passwd and group, in order, without the `[NOTFOUND=return]` actions between them.
fn account_sources(nsswitch: &str) -> Vec<String> {
    nsswitch
        .lines()
        .map(|l| l.split('#').next().unwrap_or_default())
        .filter_map(|l| l.split_once(':'))
        .filter(|(db, _)| matches!(db.trim(), "passwd" | "group"))
        .flat_map(|(_, sources)| {
            // `[NOTFOUND=return]` and the like say what to do after a source; they are not sources.
            let mut plain = String::new();
            let mut skip = false;
            for c in sources.chars() {
                match c {
                    '[' => skip = true,
                    ']' => skip = false,
                    _ if !skip => plain.push(c),
                    _ => {}
                }
            }
            plain
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The first source `nsswitch.conf` names for passwd or group that is not one whose ids a file lists
/// ([`LOCAL_ACCOUNT_SOURCES`]: `files`, `compat`, `systemd`, `extrausers`): `sss`, `winbind`, `ldap`, `oslogin`, `aad`, `nis`,
/// `db`, anything a third party adds. Those hand out accounts that `getpwuid` can find and no file lists, so a block of ids
/// cannot be proved free by reading files. A list of the local ones, not of the remote ones: a source nobody here has heard of
/// is not proved to stay out of the block.
pub fn remote_accounts(nsswitch: &str) -> Option<String> {
    account_sources(nsswitch)
        .into_iter()
        .find(|src| !LOCAL_ACCOUNT_SOURCES.contains(&src.as_str()))
}

/// Why the ids of this server's accounts cannot be proved free of the default subuid base by reading files, when they cannot:
/// a source other than the local ones ([`remote_accounts`]); `compat` with a line starting with `+` in `/etc/passwd` or
/// `/etc/group` (NIS accounts no file lists); any systemd userdb record in `userdb` ([`USERDB_SUFFIXES`]), whose JSON can carry
/// any uid or gid. The text fits "takes accounts from ...". `None` when all of them are in the files that are read.
///
/// The records are not parsed: one is enough to need the admin's base, which is also what the install's pre-flight (a shell, no
/// JSON parser) can say, so the two cannot disagree.
pub fn unlisted_accounts(
    nsswitch: &str,
    passwd: &str,
    group: &str,
    userdb: &[PathBuf],
) -> Option<String> {
    if let Some(source) = remote_accounts(nsswitch) {
        return Some(format!(
            "a source other than files ({source} in nsswitch.conf)"
        ));
    }
    let plus = |text: &str| text.lines().any(|l| l.starts_with('+'));
    if account_sources(nsswitch).iter().any(|s| s == COMPAT_SOURCE)
        && let Some(db) = [("passwd", passwd), ("group", group)]
            .into_iter()
            .find_map(|(db, text)| plus(text).then_some(db))
    {
        return Some(format!(
            "NIS accounts (a line starting with `+` in {db}, and {COMPAT_SOURCE} in nsswitch.conf)"
        ));
    }
    userdb.iter().find_map(|dir| {
        std::fs::read_dir(dir)
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .find(|n| USERDB_SUFFIXES.iter().any(|s| n.ends_with(s)))
            .map(|n| format!("systemd userdb records ({})", dir.join(n).display()))
    })
}

/// Every id of an account in `passwd` or a group in `group` (`name:x:id:...`): single ids, as ranges of one.
pub fn account_ids(passwd: &str, group: &str) -> Vec<(u32, u32)> {
    let ids = |text: &str, field: usize| -> Vec<(u32, u32)> {
        text.lines()
            .filter_map(|l| l.split(':').nth(field)?.trim().parse::<u32>().ok())
            .map(|id| (id, 1))
            .collect()
    };
    let mut v = ids(passwd, 2);
    v.extend(ids(passwd, 3));
    v.extend(ids(group, 2));
    v
}

/// The id ranges a directory service maps accounts into, from `sssd.conf` (`ldap_idmap_range_min`/`_max`, and for a domain with
/// `id_provider = ad` or `ldap_id_mapping = true` and no explicit range, SSSD's default of 200000 to 2000200000) and from
/// `smb.conf` (`idmap config DOMAIN : range = A-B`). A block that overlaps one is never given.
pub fn idmap_ranges(sssd: &str, smb: &str) -> Vec<(u32, u32)> {
    let mut out = vec![];
    // sssd.conf: INI sections; the pieces of the section in progress.
    let mut section: Option<(Option<u32>, Option<u32>, bool)> = None;
    let close = |sec: Option<(Option<u32>, Option<u32>, bool)>, out: &mut Vec<(u32, u32)>| {
        if let Some((min, max, maps)) = sec
            && (min.is_some() || max.is_some() || maps)
        {
            let (lo, hi) = (min.unwrap_or(200_000), max.unwrap_or(2_000_200_000));
            out.push((lo, hi.saturating_sub(lo).saturating_add(1)));
        }
    };
    for line in sssd.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            close(section.take(), &mut out);
            // The line [`read_sssd`] puts between files: keys that follow it belong to no domain.
            section = (line != SSSD_FILE_BOUNDARY).then_some((None, None, false));
        } else if let (Some(sec), Some((k, v))) = (section.as_mut(), line.split_once('=')) {
            let (k, v) = (k.trim(), v.trim());
            match k {
                "ldap_idmap_range_min" => sec.0 = v.parse().ok(),
                "ldap_idmap_range_max" => sec.1 = v.parse().ok(),
                "id_provider" if v == "ad" => sec.2 = true,
                "ldap_id_mapping" if v.eq_ignore_ascii_case("true") => sec.2 = true,
                _ => {}
            }
        }
    }
    close(section.take(), &mut out);
    for line in smb.lines() {
        let line = line.trim();
        let Some(rest) = line.strip_prefix("idmap config") else {
            continue;
        };
        let Some((key, value)) = rest.split_once('=') else {
            continue;
        };
        if !key.trim_end().ends_with("range") {
            continue;
        }
        if let Some((a, b)) = value.trim().split_once('-')
            && let (Ok(a), Ok(b)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>())
        {
            out.push((a, b.saturating_sub(a).saturating_add(1)));
        }
    }
    out
}

const SSSD_FILE_BOUNDARY: &str = "[atlas-file-boundary]";

/// `sssd.conf` followed by the `conf.d/*.conf` beside it in name order (SSSD reads them in that order; realmd and most packages
/// put their domains there), each file set off by a section line of its own so that keys of one never land in the section of
/// another. A file that cannot be read adds nothing.
pub fn read_sssd(conf: &Path) -> String {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let mut text = read(conf);
    let mut drops: Vec<_> = conf
        .parent()
        .map(|d| d.join("conf.d"))
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension().is_some_and(|x| x == "conf")
                && !p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    drops.sort();
    for d in drops {
        text.push_str(&format!("\n{SSSD_FILE_BOUNDARY}\n"));
        text.push_str(&read(&d));
    }
    text
}

/// `smb.conf` followed by the files its `include = <path>` lines name: one level, as a path without a macro (`%U`, `%m`) can
/// be read ahead of time. An included file's own includes are not followed.
pub fn read_smb(conf: &Path) -> String {
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let mut text = read(conf);
    let includes: Vec<String> = text
        .lines()
        .filter_map(|l| l.split_once('='))
        .filter(|(k, _)| k.trim() == "include")
        .map(|(_, v)| v.trim().to_string())
        .filter(|v| !v.is_empty() && !v.contains('%'))
        .collect();
    for path in includes {
        text.push('\n');
        text.push_str(&read(Path::new(&path)));
    }
    text
}

/// The ranges `/etc/subuid` or `/etc/subgid` (`name:start:count` lines) give to anyone but `except`.
pub fn subid_ranges_of(text: &str, except: &str) -> Vec<(u32, u32)> {
    text.lines()
        .filter_map(|l| {
            let mut f = l.split(':');
            let (name, start, count) = (f.next()?, f.next()?, f.next()?);
            (name != except).then_some((start.trim().parse().ok()?, count.trim().parse().ok()?))
        })
        .collect()
}

/// Whether the file gives `user` exactly `(start, count)`.
pub fn has_subid_range(text: &str, user: &str, start: u32, count: u32) -> bool {
    text.lines()
        .any(|l| l.trim() == format!("{user}:{start}:{count}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "linux")]
    use std::os::fd::AsRawFd as _;

    // F3a: a directory service in NSS, and the id ranges it maps accounts into.
    #[test]
    fn a_directory_service_in_nsswitch_is_found_and_its_id_ranges_are_read() {
        let remote = |t: &str| remote_accounts(t);
        assert_eq!(
            remote("passwd: files systemd\ngroup: files systemd\n"),
            None
        );
        assert_eq!(
            remote("passwd: compat systemd extrausers\ngroup: compat extrausers\n"),
            None
        );
        assert_eq!(
            remote("passwd:         files sss systemd\n").as_deref(),
            Some("sss")
        );
        assert_eq!(
            remote("group: files winbind # comment\n").as_deref(),
            Some("winbind")
        );
        assert_eq!(remote("passwd: compat ldap\n").as_deref(), Some("ldap"));
        // Every other source is remote: a list of the local ones, not of the ones somebody thought of.
        for (text, want) in [
            ("passwd: files cache_oslogin oslogin\n", "cache_oslogin"),
            ("group: files aad\n", "aad"),
            ("passwd: files nis\n", "nis"),
            ("passwd: db files\n", "db"),
            ("passwd: files vendorx\n", "vendorx"),
        ] {
            assert_eq!(remote(text).as_deref(), Some(want), "{text}");
        }
        assert_eq!(
            remote("hosts: files sss\n"),
            None,
            "only passwd and group are about ids"
        );
        // What follows a source in brackets is an action, not a source, whatever it holds.
        assert_eq!(
            remote("passwd: files [SUCCESS=merge NOTFOUND=return] systemd\n"),
            None
        );
        assert_eq!(
            remote("passwd: files [NOTFOUND=return] sss\n").as_deref(),
            Some("sss")
        );
        // sssd: an explicit range, the AD default (no range written), and a domain that maps nothing.
        let sssd = "[sssd]\ndomains = a, b, c\n[domain/a]\nid_provider = ldap\nldap_idmap_range_min = 1000000\nldap_idmap_range_max = 1999999\n\
                    [domain/b]\nid_provider = ad\n[domain/c]\nid_provider = files\n";
        assert_eq!(
            idmap_ranges(sssd, ""),
            vec![(1_000_000, 1_000_000), (200_000, 2_000_000_001)]
        );
        let smb = "[global]\n   idmap config * : backend = tdb\n   idmap config * : range = 3000-7999\n   idmap config CORP : range = 10000 - 999999\n";
        assert_eq!(idmap_ranges("", smb), vec![(3000, 5000), (10_000, 990_000)]);
    }

    // F3a: the drop-ins of sssd and the files smb.conf includes are read too, in order.
    #[test]
    fn sssd_drop_ins_and_smb_includes_are_part_of_the_idmap_ranges() {
        let d = tempfile::tempdir().unwrap();
        let sssd = d.path().join("sssd.conf");
        std::fs::create_dir(d.path().join("conf.d")).unwrap();
        std::fs::write(&sssd, "[sssd]\ndomains = a\n").unwrap();
        std::fs::write(
            d.path().join("conf.d/20-b.conf"),
            "[domain/b]\nid_provider = ldap\nldap_idmap_range_min = 3000000\nldap_idmap_range_max = 3999999\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("conf.d/10-a.conf"),
            "[domain/a]\nid_provider = ad\n",
        )
        .unwrap();
        // Not a drop-in: wrong suffix, and a hidden file.
        std::fs::write(
            d.path().join("conf.d/30-c.conf.bak"),
            "[domain/c]\nid_provider = ad\n",
        )
        .unwrap();
        std::fs::write(
            d.path().join("conf.d/.40.conf"),
            "[domain/d]\nid_provider = ad\n",
        )
        .unwrap();
        // A drop-in that is only keys never lands in the section of the one before it.
        std::fs::write(
            d.path().join("conf.d/15-keys.conf"),
            "ldap_idmap_range_min = 5\n",
        )
        .unwrap();
        assert_eq!(
            idmap_ranges(&read_sssd(&sssd), ""),
            vec![(200_000, 2_000_000_001), (3_000_000, 1_000_000)]
        );
        let extra = d.path().join("domains.conf");
        std::fs::write(&extra, "idmap config CORP : range = 10000-19999\n").unwrap();
        let smb = d.path().join("smb.conf");
        std::fs::write(
            &smb,
            format!(
                "[global]\n   idmap config * : range = 3000-7999\n   include = {}\n   include = /nonexistent/%U.conf\n",
                extra.display()
            ),
        )
        .unwrap();
        // The included file's own include is not followed (one level).
        let deeper = d.path().join("deeper.conf");
        std::fs::write(&deeper, "idmap config DEEP : range = 50000-59999\n").unwrap();
        std::fs::write(
            &extra,
            format!(
                "idmap config CORP : range = 10000-19999\ninclude = {}\n",
                deeper.display()
            ),
        )
        .unwrap();
        assert_eq!(
            idmap_ranges("", &read_smb(&smb)),
            vec![(3000, 5000), (10_000, 10_000)]
        );
        // Nothing there: nothing read.
        assert_eq!(read_sssd(&d.path().join("none/sssd.conf")), "");
        assert_eq!(read_smb(&d.path().join("none.conf")), "");
    }
}
