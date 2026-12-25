//! What the tests of the sibling modules share.

use super::*;
use crate::crew::spawn::provision::rules::chain_name;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use super::egress::tests::FakeResolver;
// ---- per-crewmate egress (#693) ---------------------------------------------------------------

pub(super) const USER: &str = "atlas-cm-3f2a9c1e5b7d";

pub(super) fn cfg() -> PlanCfg {
    PlanCfg {
        crew: "atlas-crew".into(),
        cm_root: "/var/lib/atlas-cm".into(),
    }
}

// Records what a plan would do; `exists` says which users are already there.
#[derive(Default)]
pub(super) struct Rec {
    pub(super) log: Mutex<Vec<String>>,
    pub(super) exists: bool,
    pub(super) fail_on: Option<&'static str>,
}

impl Host for Rec {
    fn user_exists(&self, _: &str) -> bool {
        self.exists
    }
    fn run(&self, argv: &[&str]) -> io::Result<()> {
        self.log.lock().push(argv.join(" "));
        if self.fail_on == Some(argv[0]) {
            return Err(io::Error::other("boom"));
        }
        Ok(())
    }
    fn dir(&self, p: &Path, m: u32, o: &Who, _: &str) -> io::Result<()> {
        self.log
            .lock()
            .push(format!("dir {} {m:o} {o:?}", p.display()));
        Ok(())
    }
    fn file(&self, p: &Path, m: u32, o: &Who, _: &str) -> io::Result<()> {
        self.log
            .lock()
            .push(format!("file {} {m:o} {o:?}", p.display()));
        Ok(())
    }
    fn kill_user(&self, u: &str) -> io::Result<()> {
        self.log.lock().push(format!("kill {u}"));
        Ok(())
    }
    fn remove_tree(&self, p: &Path) -> io::Result<()> {
        self.log.lock().push(format!("rm {}", p.display()));
        Ok(())
    }
    fn egress(&self) -> io::Result<()> {
        self.log.lock().push("egress".into());
        Ok(())
    }
    fn net(&self, user: &str) -> io::Result<()> {
        self.log.lock().push(format!("net {user}"));
        Ok(())
    }
    fn net_remove(&self, user: &str) -> io::Result<()> {
        self.log.lock().push(format!("net_remove {user}"));
        Ok(())
    }
    fn set_egress(&self, user: &str, spec: &Spec) -> io::Result<Applied> {
        self.log.lock().push(format!("set_egress {user}"));
        Ok(egress::resolve(
            spec,
            &egress::tests::FakeResolver::default(),
            None,
        ))
    }
}

pub(super) fn run_plan(rec: &Rec, steps: &[Step]) -> io::Result<()> {
    execute(rec, &cfg(), USER, steps)
}

/// A System over temp files: passwd, state, rules, and an `nft` that records what it is asked.
pub(super) struct Sandbox {
    pub(super) _dir: tempfile::TempDir,
    pub(super) system: System,
    pub(super) nft_log: PathBuf,
    pub(super) resolver: Arc<FakeResolver>,
}

pub(super) struct Shared(Arc<FakeResolver>);

impl Resolver for Shared {
    fn lookup(&self, name: &str) -> io::Result<Vec<std::net::IpAddr>> {
        self.0.lookup(name)
    }
}

pub(super) fn sandbox(users: &[&str]) -> Sandbox {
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
    pub(super) fn rules(&self) -> String {
        std::fs::read_to_string(&self.system.rules).unwrap()
    }
    pub(super) fn nft_calls(&self) -> Vec<String> {
        std::fs::read_to_string(&self.nft_log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }
}

pub(super) const A: &str = "atlas-cm-aaaaaaaaaaaa";

pub(super) const B: &str = "atlas-cm-bbbbbbbbbbbb";

pub(super) fn spec(ssh: bool, hosts: &[&str], ports: &[u16]) -> Spec {
    Spec {
        ssh,
        deny_hosts: hosts.iter().map(|s| s.to_string()).collect(),
        allow_ports: ports.to_vec(),
    }
}

/// The text of one user's chain.
pub(super) fn chain(rules: &str, user: &str) -> String {
    let name = chain_name(user);
    let start = rules
        .find(&format!("  chain {name} {{"))
        .unwrap_or_else(|| panic!("no chain {name}\n{rules}"));
    let end = rules[start..].find("\n  }\n").unwrap();
    rules[start..start + end].to_string()
}

pub(super) fn mode_of(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o7777
}

pub(super) fn turn_on(sb: &Sandbox) {
    let st = netns::NetState {
        enabled: true,
        ..Default::default()
    };
    st.save(&sb.system.net_state).unwrap();
}
