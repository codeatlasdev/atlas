use super::*;
use std::os::unix::fs::PermissionsExt;
// ---- per-crewmate egress (#693) ---------------------------------------------------------------

use super::egress::tests::FakeResolver;

// CI (Rust Linux, root tests, 2026-11-17): `userdel` failed with "cannot lock /etc/passwd; try again later."
// while another test held the lock. Another process holding it (an apt run, a second useradd) is ordinary
// on a real server too, and shadow-utils itself says to try again: a busy lock is retried, anything else is not.
#[test]
fn a_busy_passwd_lock_is_retried_and_any_other_failure_is_not() {
    let busy = "userdel: cannot lock /etc/passwd; try again later.";
    let mut tries = 0;
    let r = retry_locked(
        5,
        |_| {},
        || {
            tries += 1;
            if tries < 3 {
                Err(busy.to_owned())
            } else {
                Ok(())
            }
        },
    );
    assert!(r.is_ok() && tries == 3, "{r:?} after {tries}");

    let mut tries = 0;
    let r = retry_locked(
        5,
        |_| {},
        || {
            tries += 1;
            Err("userdel: user 'x' does not exist".to_owned())
        },
    );
    assert_eq!(
        (r.unwrap_err(), tries),
        ("userdel: user 'x' does not exist".to_owned(), 1)
    );

    // Bounded: a lock that never frees fails with the tool's own message after the last try.
    let mut tries = 0;
    let mut waited = std::time::Duration::ZERO;
    let r = retry_locked(
        5,
        |d| waited += d,
        || {
            tries += 1;
            Err("useradd: cannot lock /etc/group; try again later.".to_owned())
        },
    );
    assert_eq!(tries, 5);
    assert!(r.unwrap_err().contains("cannot lock /etc/group"));
    assert!(
        waited >= std::time::Duration::from_secs(1) && waited <= std::time::Duration::from_secs(10),
        "{waited:?}"
    );
}

/// A System over temp files: passwd, state, rules, and an `nft` that records what it is asked.
struct Sandbox {
    _dir: tempfile::TempDir,
    system: System,
    nft_log: PathBuf,
    resolver: Arc<FakeResolver>,
}

struct Shared(Arc<FakeResolver>);

impl Resolver for Shared {
    fn lookup(&self, name: &str) -> io::Result<Vec<std::net::IpAddr>> {
        self.0.lookup(name)
    }
}

fn sandbox(users: &[&str]) -> Sandbox {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("sbin");
    std::fs::create_dir_all(&bin).unwrap();
    let nft_log = dir.path().join("nft.log");
    let nft = bin.join("nft");
    std::fs::write(
        &nft,
        format!(
            "#!/bin/sh\necho \"$*\" >> {log}\n[ \"$1\" = -c ] && [ -e {fail} ] && {{ echo 'syntax error' >&2; exit 1; }}\n[ \"$1 $2\" = 'list tables' ] && [ ! -e {missing} ] && {{ echo 'table inet atlas_crew'; echo 'table inet atlas_crew_net'; }}\nexit 0\n",
            log = nft_log.display(),
            fail = dir.path().join("nft-fails").display(),
            missing = dir.path().join("table-missing").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&nft, std::fs::Permissions::from_mode(0o755)).unwrap();
    let passwd = dir.path().join("passwd");
    let text: String = users
        .iter()
        .map(|u| format!("{u}:x:999:999::/x:/usr/sbin/nologin\n"))
        .collect();
    std::fs::write(&passwd, format!("root:x:0:0::/root:/bin/bash\n{text}")).unwrap();
    let resolver = Arc::new(FakeResolver::default());
    let mut system = System::new(cfg());
    system.sbin = vec![bin.to_string_lossy().into_owned()];
    system.state = dir.path().join("egress-state.json");
    system.rules = dir.path().join("egress.nft");
    system.passwd = passwd;
    // What a block of subuids is checked against: nothing of this machine's own.
    system.group = dir.path().join("group");
    system.nsswitch = dir.path().join("nsswitch.conf");
    system.sssd_conf = dir.path().join("sssd.conf");
    system.smb_conf = dir.path().join("smb.conf");
    system.extrausers = dir.path().join("extrausers");
    system.userdb = vec![dir.path().join("userdb-etc"), dir.path().join("userdb-run")];
    system.resolv = dir.path().join("resolv.conf");
    system.net_state = dir.path().join("netns.json");
    system.net_rules = dir.path().join("netns.nft");
    system.resolved = dir.path().join("resolved.conf");
    system.subids_enabled = false;
    system.subuid = dir.path().join("subuid");
    system.subgid = dir.path().join("subgid");
    system.resolver = Box::new(Shared(resolver.clone()));
    Sandbox {
        _dir: dir,
        system,
        nft_log,
        resolver,
    }
}

impl Sandbox {
    fn rules(&self) -> String {
        std::fs::read_to_string(&self.system.rules).unwrap()
    }
    fn nft_calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.nft_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

// What the service does for one request: resolves, remembers, writes the file and loads it (checked first).
#[test]
fn setting_a_users_egress_resolves_remembers_writes_and_loads_the_rules() {
    let sb = sandbox(&[A, B]);
    sb.resolver.set("prod.example.com", &["203.0.113.7"]);
    let applied = sb
        .system
        .set_egress(A, &spec(false, &["prod.example.com"], &[8080]))
        .unwrap();
    assert!(!applied.ssh);
    assert_eq!(applied.hosts["prod.example.com"], ["203.0.113.7"]);
    assert_eq!(applied.ports, [80, 443, 8080]);
    let rules = sb.rules();
    assert!(
        chain(&rules, A).contains("ip daddr { 203.0.113.7 } reject"),
        "{rules}"
    );
    assert!(chain(&rules, A).contains("tcp dport 22 reject"), "{rules}");
    // B has none of it.
    assert!(!chain(&rules, B).contains("203.0.113.7"), "{rules}");
    let file = sb.system.rules.to_string_lossy().into_owned();
    assert_eq!(
        sb.nft_calls(),
        [format!("-c -f {file}.new"), format!("-f {file}")],
        "the new text checked beside the file, then the file loaded"
    );
    assert!(!sb.system.rules.with_extension("nft.new").exists());
}

// The rules of every other user survive the next change: they are rebuilt from the state file, not from what one
// request carried (which is also what a restart of the service and the next `useradd` do).
#[test]
fn another_users_change_and_a_new_user_keep_what_was_set_for_the_first() {
    let sb = sandbox(&[A, B]);
    sb.resolver.set("prod.example.com", &["203.0.113.7"]);
    sb.system
        .set_egress(A, &spec(false, &["prod.example.com"], &[]))
        .unwrap();
    sb.system.set_egress(B, &spec(true, &[], &[9000])).unwrap();
    // A fresh service over the same files (a restart), asked to rewrite the rules the way a provision does.
    let mut again = System::new(cfg());
    again.sbin = sb.system.sbin.clone();
    again.state = sb.system.state.clone();
    again.rules = sb.system.rules.clone();
    again.passwd = sb.system.passwd.clone();
    again.resolv = sb.system.resolv.clone();
    again.egress().unwrap();
    let rules = sb.rules();
    assert!(
        chain(&rules, A).contains("203.0.113.7")
            && chain(&rules, A).contains("tcp dport 22 reject"),
        "{rules}"
    );
    assert!(
        chain(&rules, B).contains("tcp dport { 22, 80, 443, 9000 } accept"),
        "{rules}"
    );
}

// A deleted crewmate takes its record with it: the next user that gets the name starts from the defaults.
#[test]
fn a_user_that_is_gone_loses_its_record_and_its_chain() {
    let sb = sandbox(&[A]);
    sb.system.set_egress(A, &spec(false, &[], &[])).unwrap();
    std::fs::write(&sb.system.passwd, "root:x:0:0::/root:/bin/bash\n").unwrap();
    sb.system.egress().unwrap();
    assert!(!sb.rules().contains("chain cm_"), "{}", sb.rules());
    assert!(State::load(&sb.system.state).unwrap().users.is_empty());
}

// The resolver is down for this refresh: the addresses seen last stay denied.
#[test]
fn a_refresh_while_the_resolver_fails_keeps_the_denied_addresses() {
    let sb = sandbox(&[A]);
    sb.resolver.set("prod.example.com", &["203.0.113.7"]);
    let s = spec(true, &["prod.example.com"], &[]);
    sb.system.set_egress(A, &s).unwrap();
    sb.resolver.forget("prod.example.com");
    let again = sb.system.set_egress(A, &s).unwrap();
    assert_eq!(again.hosts["prod.example.com"], ["203.0.113.7"]);
    assert_eq!(again.unresolved, ["prod.example.com"]);
    assert!(chain(&sb.rules(), A).contains("203.0.113.7"));
    // Its address moved: the new one replaces the old.
    sb.resolver.set("prod.example.com", &["203.0.113.8"]);
    sb.system.set_egress(A, &s).unwrap();
    let c = chain(&sb.rules(), A);
    assert!(
        c.contains("203.0.113.8") && !c.contains("203.0.113.7"),
        "{c}"
    );
}

#[test]
fn a_request_that_cannot_be_applied_changes_nothing() {
    let sb = sandbox(&[A]);
    // Not a crewmate user, a user that does not exist, a spec that does not check.
    assert!(sb.system.set_egress("root", &Spec::default()).is_err());
    assert!(
        sb.system
            .set_egress(B, &Spec::default())
            .unwrap_err()
            .to_string()
            .contains("does not exist")
    );
    assert!(sb.system.set_egress(A, &spec(false, &[], &[22])).is_err());
    assert!(
        sb.system
            .set_egress(A, &spec(true, &["https://prod"], &[]))
            .is_err()
    );
    assert!(!sb.system.state.exists() && !sb.system.rules.exists() && sb.nft_calls().is_empty());
}

// F11: a text nft refuses never replaces the rules file the boot-time unit replays, and the kernel keeps what it had.
#[test]
fn a_ruleset_that_fails_the_check_never_replaces_the_good_file() {
    let sb = sandbox(&[A]);
    sb.system.set_egress(A, &spec(true, &[], &[])).unwrap();
    let good = sb.rules();
    std::fs::write(sb._dir.path().join("nft-fails"), "").unwrap();
    let e = sb
        .system
        .set_egress(A, &spec(false, &[], &[9000]))
        .unwrap_err()
        .to_string();
    assert!(e.contains("syntax error"), "{e}");
    assert_eq!(
        sb.rules(),
        good,
        "the file the unit replays is the old, good one"
    );
    assert!(
        !sb.system.rules.with_extension("nft.new").exists(),
        "no temp file is left"
    );
    assert_eq!(
        sb.nft_calls()
            .iter()
            .filter(|c| !c.starts_with("-c"))
            .count(),
        1,
        "only the first set was loaded: {:?}",
        sb.nft_calls()
    );
}

// F10: what each crewmate may reach is the owner's business; the state file is root's alone.
#[test]
fn the_state_file_is_owner_only() {
    let sb = sandbox(&[A]);
    sb.system
        .set_egress(A, &spec(true, &["203.0.113.0/24"], &[]))
        .unwrap();
    assert_eq!(mode_of(&sb.system.state), 0o600);
}

// F9: name lookups go to the machine's own resolvers; port 53 to any other address is not a lookup.
#[test]
fn dns_is_accepted_only_to_the_resolvers_the_machine_is_configured_with() {
    let sb = sandbox(&[A]);
    std::fs::write(
        &sb.system.resolv,
        "# c\nnameserver 127.0.0.53\nnameserver 2001:db8::53\nsearch x\n",
    )
    .unwrap();
    sb.system.set_egress(A, &spec(true, &[], &[])).unwrap();
    let c = chain(&sb.rules(), A);
    assert!(
        c.contains("ip daddr { 127.0.0.53 } meta l4proto { udp, tcp } th dport 53 accept"),
        "{c}"
    );
    assert!(
        c.contains("ip6 daddr { 2001:db8::53 } meta l4proto { udp, tcp } th dport 53 accept"),
        "{c}"
    );
    assert!(
        !c.contains("    udp dport 53 accept"),
        "no lookup to any address: {c}"
    );
    assert!(
        c.find("th dport 53").unwrap() < c.find("ip daddr 127.0.0.0/8 drop").unwrap(),
        "{c}"
    );
    // No readable resolver configuration: lookups keep working, as before.
    std::fs::remove_file(&sb.system.resolv).unwrap();
    sb.system.set_egress(A, &spec(true, &[], &[])).unwrap();
    assert!(chain(&sb.rules(), A).contains("udp dport 53 accept"));
}

// A state file that cannot be read is an error, never an empty state: rewriting the table from nothing would lift
// every owner's rules.
#[test]
fn an_unreadable_state_file_stops_the_rules_from_being_rewritten() {
    let sb = sandbox(&[A]);
    std::fs::write(&sb.system.state, "{ not json").unwrap();
    let e = sb
        .system
        .set_egress(A, &Spec::default())
        .unwrap_err()
        .to_string();
    assert!(e.contains("remove the file"), "{e}");
    assert!(sb.system.egress().is_err());
    assert!(!sb.system.rules.exists() && sb.nft_calls().is_empty());
    std::fs::write(&sb.system.state, r#"{"version": 9, "users": {}}"#).unwrap();
    assert!(
        sb.system
            .egress()
            .unwrap_err()
            .to_string()
            .contains("version 9")
    );
}

// Needs root on Linux: the real `useradd`/`userdel`/`chown` path of the provisioning service. Run by
// the root CI job (`sudo -E cargo test -p atlas-host crew::spawn -- --ignored`). Creates a throwaway
// crewmate user and directory tree and removes both.
#[test]
#[ignore = "needs root on Linux: creates and deletes a system user (see docs/contributing.md)"]
fn a_real_provision_creates_the_user_and_modes_and_a_real_deprovision_removes_them() {
    assert_eq!(atlas_core::sys::euid(), 0, "this test must run as root");
    let t = tempfile::tempdir().unwrap();
    std::fs::set_permissions(t.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    let user = "atlas-cm-eeeeeeeeeeee";
    let cfg = PlanCfg {
        crew: "root".into(),
        cm_root: t.path().to_string_lossy().into_owned(),
    };
    // No nft in the sandbox: the real host minus the firewall step.
    struct NoNft(System);
    impl Host for NoNft {
        fn user_exists(&self, u: &str) -> bool {
            self.0.user_exists(u)
        }
        fn run(&self, a: &[&str]) -> io::Result<()> {
            self.0.run(a)
        }
        fn dir(&self, p: &Path, m: u32, o: &Who, c: &str) -> io::Result<()> {
            self.0.dir(p, m, o, c)
        }
        fn file(&self, p: &Path, m: u32, o: &Who, c: &str) -> io::Result<()> {
            self.0.file(p, m, o, c)
        }
        fn kill_user(&self, u: &str) -> io::Result<()> {
            self.0.kill_user(u)
        }
        fn remove_tree(&self, p: &Path) -> io::Result<()> {
            self.0.remove_tree(p)
        }
        fn egress(&self) -> io::Result<()> {
            Ok(())
        }
        fn set_egress(&self, _: &str, _: &Spec) -> io::Result<Applied> {
            Ok(Applied::default())
        }
    }
    let host = NoNft(System::new(cfg.clone()));
    struct Cleanup<'a>(&'a NoNft, &'a PlanCfg);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = execute(
                self.0,
                self.1,
                "atlas-cm-eeeeeeeeeeee",
                &deprovision_plan(self.1, "atlas-cm-eeeeeeeeeeee", true).unwrap(),
            );
        }
    }
    let _guard = Cleanup(&host, &cfg);
    execute(&host, &cfg, user, &provision_plan(&cfg, user).unwrap()).unwrap();
    let ids = super::super::exec::lookup(user).unwrap();
    assert_ne!(ids.uid, 0);
    let dir = t.path().join("eeeeeeeeeeee");
    let meta = |p: &str| std::fs::metadata(dir.join(p)).unwrap();
    use std::os::unix::fs::MetadataExt;
    let work = meta("work");
    assert_eq!(work.permissions().mode() & 0o7777, 0o2770);
    // hostd reaches it through the crew user's group (here root's: the crew user stands in as root).
    assert_eq!(work.uid(), ids.uid);
    assert_eq!(work.gid(), 0);
    assert_eq!(meta("home").permissions().mode() & 0o7777, 0o700);
    assert_eq!(meta("home").gid(), ids.gid, "$HOME is the crewmate's alone");
    // crew-runtime: owned by the crew user (root here), group the crewmate's.
    let rt = meta("crew-runtime");
    assert_eq!((rt.uid(), rt.gid()), (0, ids.gid));
    assert_eq!(meta("memory.md").permissions().mode() & 0o7777, 0o660);
    // The crewmate's directory is root's: it can enter it and never replace what is in it.
    let top = std::fs::metadata(&dir).unwrap();
    assert_eq!(
        (top.uid(), top.gid(), top.permissions().mode() & 0o7777),
        (0, 0, 0o711)
    );
    // A link planted where `memory.md` is (as the old crewmate-owned directory allowed) is refused by the
    // real service, and root's file behind it keeps its owner and mode.
    let secret = t.path().join("secret");
    std::fs::write(&secret, b"x").unwrap();
    std::fs::set_permissions(&secret, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::fs::remove_file(dir.join("memory.md")).unwrap();
    std::os::unix::fs::symlink(&secret, dir.join("memory.md")).unwrap();
    let e = execute(&host, &cfg, user, &provision_plan(&cfg, user).unwrap()).unwrap_err();
    assert!(e.to_string().contains("symbolic link"), "{e}");
    let s = std::fs::metadata(&secret).unwrap();
    assert_eq!((s.uid(), s.permissions().mode() & 0o7777), (0, 0o600));
    std::fs::remove_file(dir.join("memory.md")).unwrap();
    // Idempotent.
    execute(&host, &cfg, user, &provision_plan(&cfg, user).unwrap()).unwrap();
    // Removal takes the user and the tree.
    execute(
        &host,
        &cfg,
        user,
        &deprovision_plan(&cfg, user, true).unwrap(),
    )
    .unwrap();
    assert!(super::super::exec::lookup(user).is_err());
    assert!(!dir.exists());
}

// Docker's FORWARD policy is drop: the two accepts go into DOCKER-USER once, only when that chain exists.
#[test]
fn the_accepts_docker_needs_are_added_once_and_only_where_docker_has_its_chain() {
    let sb = sandbox(&[A]);
    turn_on(&sb);
    let bin = sb.system.sbin[0].clone();
    let log = std::path::Path::new(&bin).join("ipt.log");
    let state = std::path::Path::new(&bin).join("ipt.rules");
    let ipt = std::path::Path::new(&bin).join("iptables");
    std::fs::write(
        &ipt,
        format!(
            "#!/bin/sh\necho \"$*\" >> {log}\ncase \" $* \" in *' -S DOCKER-USER '*) [ -e {has} ] || exit 1; exit 0;; *' -C '*) grep -qxF -- \"$*\" {state} 2>/dev/null && exit 0; exit 1;; *' -I '*) echo \"$*\" | sed 's/-I DOCKER-USER 1/-C DOCKER-USER/' >> {state}; exit 0;; esac\nexit 0\n",
            log = log.display(),
            state = state.display(),
            has = std::path::Path::new(&bin).join("has-docker").display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&ipt, std::fs::Permissions::from_mode(0o755)).unwrap();
    // No DOCKER-USER chain: nothing is added.
    sb.system.egress().unwrap();
    assert!(!std::fs::read_to_string(&log).unwrap().contains(" -I "));
    // With it: two accepts, and a second run adds none.
    std::fs::write(std::path::Path::new(&bin).join("has-docker"), "").unwrap();
    sb.system.egress().unwrap();
    sb.system.egress().unwrap();
    let inserts = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .filter(|l| l.contains(" -I DOCKER-USER "))
        .count();
    assert_eq!(inserts, 2, "{}", std::fs::read_to_string(&log).unwrap());
    // Each accept names the mark our chains set, never a whole interface: with our table missing Docker's drop applies.
    let log = std::fs::read_to_string(&log).unwrap();
    for l in log.lines().filter(|l| l.contains(" -I DOCKER-USER ")) {
        assert!(l.contains("-m connmark --mark 0xa71a -j ACCEPT"), "{l}");
    }
}

// The slot-based subuid ranges the build that offered containers wrote (from 600000) are taken back at start: they overlap
// what a person's account is given. Only crewmate users' lines outside this service's block go; nobody else's. One failing
// `usermod` does not stop the rest, and a line of a user that is gone is cut out of the file itself.
#[test]
fn legacy_subuid_ranges_of_crewmates_are_removed_past_a_failure_and_a_missing_user_and_nothing_else()
 {
    use std::os::unix::fs::PermissionsExt;
    let mut sb = sandbox(&[A, B]);
    sb.system.subids_enabled = true;
    let bin = sb.system.sbin[0].clone();
    let log = std::path::Path::new(&bin).join("usermod.log");
    let um = std::path::Path::new(&bin).join("usermod");
    // `usermod` fails for A, as it does for a user it cannot find, and works for B.
    std::fs::write(
        &um,
        format!(
            "#!/bin/sh\necho \"$*\" >> {}\ncase \"$*\" in *{A}) echo 'no such user' >&2; exit 1;; esac\n",
            log.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&um, std::fs::Permissions::from_mode(0o755)).unwrap();
    let gone = "atlas-cm-dddddddddddd";
    let inside = netns::SUBID_BASE;
    std::fs::write(
        &sb.system.subuid,
        format!(
            "alice:100000:65536\n{A}:600000:65536\n{gone}:665536:65536\n{B}:731072:65536\ncarol:{inside}:65536\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&sb.system.subuid, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(
        &sb.system.subgid,
        format!("{gone}:665536:65536\nbob:165536:65536\n"),
    )
    .unwrap();
    let e = sb.system.purge_legacy_subids().unwrap_err().to_string();
    // A's failure is reported (once, with the others of this run), and B's line was still handled.
    assert_eq!(e.matches(A).count(), 1, "{e}");
    let said = std::fs::read_to_string(&log).unwrap();
    assert!(
        said.contains(&format!("--del-subuids 731072-796607 {B}")),
        "{said}"
    );
    assert!(
        !said.contains(gone),
        "usermod was asked about a user that is gone: {said}"
    );
    let uid_text = std::fs::read_to_string(&sb.system.subuid).unwrap();
    assert!(!uid_text.contains(gone), "{uid_text}");
    for kept in [
        "alice:100000:65536",
        &format!("{A}:600000:65536"),
        &format!("carol:{inside}:65536"),
    ] {
        assert!(uid_text.contains(kept), "{kept} in {uid_text}");
    }
    assert_eq!(
        std::fs::metadata(&sb.system.subuid)
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o644
    );
    let gid_text = std::fs::read_to_string(&sb.system.subgid).unwrap();
    assert_eq!(gid_text, "bob:165536:65536\n");
}
