//! What `serve` asks of [`crate::care`]: the start of the record, the parts in the order they may fail, and the
//! commands of a part that is off.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{Care, Part, health, log, state};
use crate::paths;
use crate::protocol::{self, HostCmd};
use crate::pty::Out;
use crate::server::{Hub, ServeOpts, VIA, answer_line};

/// Before anything is said: the log gets its limit, then the last run's end is read and this one's record starts. A
/// lab keeps none.
pub(crate) fn begin(
    dir: &Path,
    registry: &Path,
    lab: bool,
    takeover: bool,
) -> (Arc<Care>, Option<log::Capture>, Crashed) {
    let capture = log::capture(&paths::log(dir));
    let care = if lab {
        Arc::new(Care::default())
    } else {
        begin_care(dir, registry, takeover)
    };
    // Only the daemon itself (its output is its log): a test that serves in-process keeps its own panic hook.
    if capture.is_some() {
        super::watch_panics(&care);
    }
    let crashed = Crashed(care.clone());
    (care, capture, crashed)
}

/// A way out on purpose, said so for the next start. Not when the folder is gone.
pub(crate) fn ended(care: &Care, dir: &Path, registry: &Path) {
    if !crate::idle::dir_gone(dir) {
        care.ending(true);
        state::copy_good(dir, registry);
    }
}

/// Every this many sweeps (about 5 minutes), the good copies of the state files are refreshed.
pub(crate) fn keep_copies(sweeps: u32, dir: &Path, registry: &Path) {
    if sweeps.is_multiple_of(150) {
        let (dir, registry) = (dir.to_path_buf(), registry.to_path_buf());
        tokio::task::spawn_blocking(move || state::copy_good(&dir, &registry));
    }
}

/// The parts held back after a crash loop, and the phone link.
pub(crate) fn phone(
    care: &Care,
    dir: &Path,
    opts: &ServeOpts,
) -> std::io::Result<(BTreeMap<Part, bool>, Arc<crate::mobile::Mobile>)> {
    let held = held_back(care);
    Ok((held, mobile(care, dir, opts)?))
}

/// Three unclean ends in a minute: terminals first, the rest one at a time.
fn held_back(care: &Care) -> BTreeMap<Part, bool> {
    let held = super::loop_plan(&care.report());
    for part in held.keys() {
        care.off(*part, "crash_loop", "");
    }
    held
}

/// The phone link; a stand-in that is never started when it cannot be loaded.
fn mobile(
    care: &Care,
    dir: &Path,
    opts: &ServeOpts,
) -> std::io::Result<Arc<crate::mobile::Mobile>> {
    let mobile = match crate::mobile::Mobile::load(dir, !opts.no_mobile_relay) {
        Ok(m) => m.loopback_only(opts.mobile_loopback),
        Err(e) => {
            care.off(Part::Phone, "failed", &e.to_string());
            crate::mobile::Mobile::off(dir)?
        }
    };
    Ok(Arc::new(mobile))
}

fn start_if_on(hub: &Arc<Hub>, part: Part) {
    if !hub.care.is_off(part) {
        hub.care.start(part, || {
            start_part(hub, part);
            Ok(())
        });
    }
}

/// The phone, then the chats the last hostd left behind.
pub(crate) fn start_links(hub: &Arc<Hub>, takeover: bool) {
    start_if_on(hub, Part::Phone);
    // A chat whose turn or engine the last hostd left behind is settled now, not when someone opens it.
    // A successor settles them once the old hostd has ended its turns (below): until then it writes their records.
    if hub.lab.is_none() && !takeover {
        start_if_on(hub, Part::Chat);
    }
}

/// The crew, then what watches this process and what brings parts back.
pub(crate) fn start_rest(hub: &Arc<Hub>, dir: &Path, held: BTreeMap<Part, bool>) {
    start_if_on(hub, Part::Crew);
    if !held.is_empty() {
        tokio::spawn(turn_back_on(Arc::downgrade(hub), hub.crew_host, held));
    }
    if hub.lab.is_none() {
        let told = Arc::downgrade(hub);
        #[cfg(unix)]
        let (rt, following) = (
            tokio::runtime::Handle::current(),
            std::sync::atomic::AtomicBool::new(false),
        );
        hub.care.on_change(move || {
            if let Some(hub) = told.upgrade() {
                hub.broadcast(json!({"ev": "hostd_health"}).to_string());
                #[cfg(unix)]
                if hub.care.report().login_ended
                    && !following.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    rt.spawn(super::new_login::follow(told.clone()));
                }
            }
        });
        let weak = Arc::downgrade(hub);
        health::watch(dir, &hub.care, health_limits(), move |why| {
            super::restart::if_safe(&weak, why)
        });
        break_for_a_test(dir);
        #[cfg(target_os = "macos")]
        tokio::spawn(super::awake::watch(
            Arc::downgrade(hub),
            health_limits().disk_every,
        ));
        #[cfg(unix)]
        super::new_login::settle(hub);
    }
}

/// What `info` says of hostd's health: nothing when nothing is wrong.
pub(crate) fn tell(care: &Care, info: &mut Value) {
    if care.any_off() {
        info["parts_off"] = json!(care.report().parts_off);
    }
    let report = care.report();
    if let Some(u) = report.unwritable {
        info["unwritable"] = json!(u);
    }
    if report.login_ended {
        info["login_ended"] = json!(true);
    }
}

/// The refusal of `request` (as it came from a phone) when its part is off.
pub(crate) fn refused_command(hub: &Hub, request: &Value) -> Option<protocol::Failure> {
    let part = Part::of_command(request["cmd"].as_str()?)?;
    hub.care.is_off(part).then(|| part_off(part))
}

/// The refusal of the command on `line` when its part is off.
pub(crate) fn refused(hub: &Hub, line: &str) -> Option<protocol::Failure> {
    if !hub.care.any_off() {
        return None;
    }
    let part = part_of(line)?;
    hub.care.is_off(part).then(|| part_off(part))
}

/// Answer one command in a task of its own: a panic in a part's command turns that part off and is answered, instead
/// of never being answered.
pub(crate) async fn answer_guarded(
    hub: Arc<Hub>,
    cmd: HostCmd,
    conn_id: u64,
    id: u64,
    tx: Out,
    via: Option<String>,
    line: String,
) {
    let (h, out) = (hub.clone(), tx.clone());
    let work = tokio::spawn(async move {
        let work = answer_line(&h, cmd, conn_id, id, &out);
        match via {
            Some(via) => VIA.scope(via, work).await,
            None => work.await,
        }
    });
    if let Err(e) = work.await
        && e.is_panic()
    {
        let why = super::panic_text(&*e.into_panic());
        let failure = match part_of(&line) {
            Some(part) => {
                hub.care.caught(part, &why);
                part_off(part)
            }
            None => why.into(),
        };
        let _ = tx.force(protocol::reply_failure(id, Err(failure)));
    }
}

/// The part of hostd the command on `line` belongs to.
fn part_of(line: &str) -> Option<Part> {
    Part::of_command(
        serde_json::from_str::<Value>(line)
            .ok()?
            .get("cmd")?
            .as_str()?,
    )
}

fn part_off(part: Part) -> protocol::Failure {
    let name = part.name();
    protocol::Failure::Coded(atlas_core::progress::Coded::new(
        protocol::PART_OFF,
        json!({"part": name}),
        // i18n-ignore: protocol message (clients show the code's sentence)
        format!("{name} is off: terminals work. See `atlas hostd --check`"),
    ))
}

/// Read the last run's end, mend damaged files and start this run's record, before anything else reads the folder.
fn begin_care(dir: &Path, registry: &Path, takeover: bool) -> Arc<Care> {
    let damaged = state::sweep(dir, registry, super::now_ms());
    let care = Arc::new(Care::open(dir));
    let end = care.begin(takeover, &atlas_core::crash::crash_dir(), || {
        atlas_core::machine::incidents::read().incidents
    });
    care.update(|r| r.damaged = damaged);
    // The app shows it on its card at its next start: the app of this folder, whoever's `~/.atlas` it runs under.
    if let Some(line) = end.and_then(|e| e.incident()) {
        let log = paths::app_log(dir);
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(log) {
            use std::io::Write;
            let _ = writeln!(f, "{} hostd-exited: {line}", super::now_ms() / 1000);
        }
    }
    care
}

/// Marks the record when the daemon leaves by a panic or by an error of its own: every way out on purpose has said
/// so first.
pub(crate) struct Crashed(Arc<Care>);
impl Drop for Crashed {
    fn drop(&mut self) {
        if !self.0.report().run.clean {
            self.0.ending(false);
        }
    }
}

fn start_part(hub: &Arc<Hub>, part: Part) {
    match part {
        Part::Phone => crate::mobile::start(hub),
        Part::Chat => {
            crate::chat::sweep(hub);
        }
        Part::Crew => {
            hub.crew_relay.start(hub);
            hub.crew.start(Arc::downgrade(hub));
        }
        // Lazy: nothing runs until a document is opened.
        Part::LanguageServers => {}
    }
}

/// The time between two parts coming back after a crash loop.
const LOOP_STEP: Duration = Duration::from_secs(30);

/// After a crash loop: one part at a time, each given a while to show it is not the one. The one being turned on is on
/// record, so a hostd that dies now leaves it off at the next start.
async fn turn_back_on(hub: std::sync::Weak<Hub>, crew_host: bool, plan: BTreeMap<Part, bool>) {
    let step = test_millis("ATLAS_HOSTD_LOOP_STEP_MS").unwrap_or(LOOP_STEP);
    let order = Part::coming_back(crew_host).into_iter();
    for part in order.filter(|p| plan.get(p) == Some(&true)) {
        tokio::time::sleep(step).await;
        let Some(hub) = hub.upgrade() else { return };
        // A phone whose identity did not load stays off.
        if part == Part::Phone && !hub.mobile.usable() {
            continue;
        }
        hub.care
            .update(|r| r.run.starting = Some(part.name().into()));
        hub.care.start(part, || {
            start_part(&hub, part);
            Ok(())
        });
    }
    tokio::time::sleep(step).await;
    if let Some(hub) = hub.upgrade() {
        hub.care.update(|r| {
            r.run.starting = None;
            r.ends.clear();
        });
    }
}

/// A duration a test sets through the environment; debug builds only.
fn test_millis(var: &str) -> Option<Duration> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var(var)
        .ok()?
        .parse()
        .ok()
        .map(Duration::from_millis)
}

fn health_limits() -> health::Limits {
    let mut limits = health::Limits::default();
    if let Some(stall) = test_millis("ATLAS_HOSTD_STALL_MS") {
        limits.stall = stall;
    }
    if let Some(every) = test_millis("ATLAS_HOSTD_DISK_MS") {
        limits.every = every;
        limits.disk_every = every;
    }
    limits
}

/// Tests (`ATLAS_HOSTD_BREAK=stall`, debug builds): block every worker of the runtime. `stall_file`: once, when
/// `<dir>/stall-now` appears.
fn break_for_a_test(dir: &Path) {
    let block = || {
        for _ in 0..256 {
            tokio::spawn(async { std::thread::sleep(Duration::from_secs(30)) });
        }
    };
    match super::fault().as_deref() {
        Some("stall") => block(),
        Some("stall_file") => {
            let file = dir.join("stall-now");
            tokio::spawn(async move {
                while std::fs::remove_file(&file).is_err() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                block();
            });
        }
        _ => {}
    }
}

/// Tests (`ATLAS_HOSTD_BREAK=main`): the main loop panics a moment after it starts.
pub(crate) async fn broken_main() {
    if super::fault().as_deref() == Some("main") {
        tokio::time::sleep(Duration::from_millis(500)).await;
        panic!("ATLAS_HOSTD_BREAK=main");
    }
    std::future::pending::<()>().await;
}
