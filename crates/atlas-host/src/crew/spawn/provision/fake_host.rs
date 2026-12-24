//! What the tests of the sibling modules share.

use super::*;
use std::os::unix::fs::PermissionsExt;
// ---- per-crewmate egress (#693) ---------------------------------------------------------------

use super::egress::tests::FakeResolver;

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
