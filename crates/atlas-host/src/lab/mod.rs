//! The lab lane: a SHADOW hostd that lets a branch's hostd code (and a phone build of that branch)
//! be validated against the maintainer's real agents without touching his installation.
//!
//! `atlas hostd --lab` runs a second daemon in its own directory (`~/.atlas/lab`: socket, pid,
//! token, mobile key, `devices.json`, invites, audit log; it never writes under the main one). It
//! is a *client* of the main daemon's socket:
//!
//! - **Mirrors** what main knows about agents: it seeds from `agent_status_all` and follows the
//!   `agent_status` / `agent_approval` / `agent_approval_done` pushes into its own
//!   [`AgentHub`](crate::agents::AgentHub), so `agent_tree`, `agent_history` and `project_*` run
//!   with THIS binary's code over the very same session files and project registry.
//! - **Forwards** what acts on terminals and agents (see [`route`]): `pty_list`, `pty_read`,
//!   `pty_write`, `pty_signal`, `agent_send`, `agent_interrupt`, `agent_approve`, `agent_launch`.
//!   Terminal output reaches the phone through a connection per attached phone ([`Link`]).
//! - **Owns nothing of main's**: it never starts the hook server (that would steal the endpoint
//!   file the user's agents read), never adopts or hands off ptys and refuses to create, kill or
//!   resize one. A prompt is held by main only for main's own phones, so the lab never makes a real
//!   agent wait on an experimental phone.
//!
//! It outlives main restarting (every `atlas update` restarts the maintainer's hostd): forwarded
//! calls fail with a clear error meanwhile and the follower reconnects and re-seeds.

#[cfg(all(test, unix))]
mod tests;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Result, anyhow};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::HostClient;
use crate::agents::AgentStatus;
use crate::protocol::HostCmd;
use crate::pty::Out;
use crate::server::Hub;

/// Directory name of the lab under the main hostd dir (`~/.atlas/lab`).
pub const DIR_NAME: &str = "lab";

/// What the lab does with one command.
#[derive(Debug, PartialEq, Eq)]
pub enum Route {
    /// Run in main's hostd and return its answer (terminals and agent actions).
    Main,
    /// Answer here, with this binary's code (agent history/tree, projects, pairing, info).
    Local,
    /// `pty_attach` / `pty_detach`: through the connection's own [`Link`] to main.
    Attach,
    /// Never done by a lab: it mirrors terminals and agents, it does not own them.
    Refuse(&'static str),
}

/// The route of every command. Exhaustive on purpose: a new `HostCmd` must choose.
pub fn route(cmd: &HostCmd) -> Route {
    use HostCmd as C;
    match cmd {
        C::PtyList {}
        | C::RunningList {}
        | C::PtyInfo { .. }
        | C::PtyRunning { .. }
        | C::PtyRead { .. }
        | C::PtyWrite { .. }
        | C::PaneFilePut { .. }
        | C::PtySignal { .. }
        | C::AgentSend { .. }
        | C::Agents {}
        | C::MailPut { .. }
        | C::MailState { .. }
        | C::MailList { .. }
        | C::MailRead { .. }
        | C::MailQuiet { .. }
        | C::MailStop { .. }
        | C::MailCrewSees { .. }
        | C::MyWork { .. }
        | C::AgentInterrupt { .. }
        | C::AgentApprove { .. }
        | C::AgentApprovalInput { .. }
        | C::AgentApproveVoice { .. }
        | C::AgentLaunch { .. }
        // The chats and their processes live in the main hostd.
        | C::Chat(_)
        | C::Folder(_)
        | C::Clone(_)
        | C::Channel(_)
        | C::PtyOpen { .. }
        | C::WorktreeCreate { .. }
        | C::WorktreeRemove { .. } => Route::Main,
        C::PtyAttach { .. } | C::PtyDetach { .. } => Route::Attach,
        C::PtyCreate(_)
        | C::PtyKill { .. }
        | C::PtyClose { .. }
        | C::PtyRestore { .. }
        | C::PtyClear { .. } | C::PtyResize { .. } => {
            Route::Refuse("lab hostd mirrors terminals, it never creates, kills or resizes one")
        }
        C::PtyResumeWith { .. } => Route::Refuse("lab hostd has no terminals of its own to continue"),
        C::PtyReturn { .. } | C::PtyResume { .. } => Route::Main,
        C::PtyAttachRaw { .. } => Route::Refuse("lab hostd has no raw terminal attach"),
        C::Computer(_) => Route::Refuse("lab hostd has no computers of its own: ask the main one"),
        C::AgentBind { .. } | C::AgentPaneExited { .. } => {
            Route::Refuse("lab hostd mirrors agents from main, it is not told about panes")
        }
        C::Upgrade { .. } => {
            Route::Refuse("lab hostd has no live upgrade: restart it with `bun run mobile:lab`")
        }
        C::UpgradeAnnounce { .. } => Route::Refuse("lab hostd is not updated by `atlas crew update`"),
        C::CrewHostStart {} => Route::Refuse("lab hostd hosts no crewmates"),
        C::AtlasUpdate {} => Route::Refuse(
            "lab hostd does not update Atlas: it follows a main hostd that does",
        ),
        C::Exec { .. }
        | C::FsList { .. }
        | C::FsRead { .. }
        | C::FsWrite { .. }
        | C::FsStat { .. }
        | C::FsMkdir { .. }
        | C::FsRename { .. }
        | C::FsRemove { .. }
        | C::FsWatch { .. }
        | C::FsUnwatch { .. }
        | C::Info {}
        | C::PushWants { .. }
        | C::AtlasUpdateCheck {}
        | C::AgentTree { .. }
        | C::AgentHistory { .. }
        | C::AgentsOverview { .. }
        | C::AgentStatusAll {}
        | C::AgentIntegrations {}
        | C::WorktreeList { .. }
        | C::ProjectList {}
        | C::ProjectDetail { .. }
        | C::ProjectLogs { .. }
        | C::ProjectService { .. }
        | C::ProjectAction { .. }
        | C::GitStatus { .. }
        | C::GitDiff { .. }
        | C::GitStage { .. }
        | C::GitUnstage { .. }
        | C::GitCommit { .. }
        | C::GitCommitMessage { .. }
        | C::GitPush { .. }
        | C::GitPrCreate { .. }
        | C::MobilePairStart {}
        | C::MobileDevices {}
        | C::MobileRevoke { .. }
        | C::MobileSetScopes { .. }
        | C::MobileRename { .. }
        | C::MobileActivity { .. }
        | C::Shutdown {}
        | C::LspOpen { .. }
        | C::LspChange { .. }
        | C::LspClose { .. }
        | C::LspSave { .. }
        | C::LspRequest { .. }
        | C::LspCancel { .. }
        | C::LspStatus {}
        | C::LspCatalog {}
        | C::LspInstall { .. }
        | C::LspUninstall { .. }
        | C::LspRestart { .. }
        | C::LspLog { .. }
        | C::LspApplyEditResult { .. }
        // The lab reaches the crew servers itself (they are remote: nothing on this Mac to spare).
        | C::CrewServers {}
        | C::CrewCall { .. } => Route::Local,
        C::CrewmateList {}
        | C::CrewAttention {}
        | C::CrewPrsReady {}
        | C::CrewRunSince { .. }
        | C::CrewTextSince { .. }
        | C::CrewSync { .. }
        | C::CrewAguiEngineGet { .. }
        | C::CrewAguiEngineSet { .. }
        | C::CrewAguiGet {}
        | C::CrewAguiSet { .. }
        | C::CrewAguiTokenCreate { .. }
        | C::CrewAguiTokenRevoke { .. }
        | C::CrewmateCreate { .. }
        | C::CrewmateUpdate { .. }
        | C::CrewmateDelete { .. }
        | C::CrewmatePause { .. }
        | C::CrewmateResume { .. }
        | C::CrewmateArchive { .. }
        | C::CrewmateSetApproval { .. }
        | C::CrewmateSetGroup { .. }
        | C::CrewmateSetFirstMate { .. }
        | C::CrewSend { .. }
        | C::CrewmateLimitsSet { .. }
        | C::GroupList {}
        | C::GroupCreate { .. }
        | C::GroupUpdate { .. }
        | C::GroupDelete { .. }
        | C::GroupPause { .. }
        | C::GroupResume { .. }
        | C::GroupInstructions { .. }
        | C::GroupInstructionsSet { .. }
        | C::GroupSecrets { .. }
        | C::GroupSecretSet { .. }
        | C::GroupSecretDelete { .. }
        | C::GroupDefaultsSet { .. }
        | C::KnowledgeList { .. }
        | C::KnowledgeAdd { .. }
        | C::KnowledgeUpdate { .. }
        | C::KnowledgeDecide { .. }
        | C::KnowledgePolicySet { .. }
        | C::TeamCreate { .. }
        | C::TeamUpdate { .. }
        | C::TeamDelete { .. }
        | C::CrewmateOrgSet { .. }
        | C::CrewmateOrgAllowDelegation { .. }
        | C::CrewmateTask { .. }
        | C::CrewmateAttachmentPut { .. }
        | C::CrewmateAttachment { .. }
        | C::CrewmateTasks { .. }
        | C::CrewmateCancel { .. }
        | C::CrewAttentionDismiss { .. }
        | C::CrewTaskUnblock { .. }
        | C::CrewmateNotifyAgain { .. }
        | C::CrewmateBudgetRaise { .. }
        | C::CrewmateMemory { .. }
        | C::CrewmateMemorySet { .. }
        | C::CrewmateMemoryArchive { .. }
        | C::CrewmateRoutineSet { .. }
        | C::CrewmateTriggersSet { .. }
        | C::CrewmateTriggerRun { .. }
        | C::CrewPrsMerge { .. }
        | C::CrewmatePrWatch { .. }
        | C::CrewmateSecretSet { .. }
        | C::CrewmateSecrets { .. }
        | C::CrewSecretRevoke { .. }
        | C::CrewSecretRestore { .. }
        | C::CrewSecretModeSet { .. }
        | C::CrewmateAnswer { .. }
        | C::CrewmateUsage { .. }
        | C::CrewmateAudit { .. }
        | C::CrewAudit { .. }
        | C::CrewAuditVerify { .. }
        | C::CrewAuditHead { .. }
        | C::CrewAuditAccept { .. }
        | C::CrewAuditKey {}
        | C::CrewTelegramSet { .. }
        | C::CrewTelegramLink { .. }
        | C::CrewVoiceStatus {}
        | C::CrewToolchainStatus {}
        | C::CrewToolchainRecord { .. }
        | C::CrewVoiceSet { .. }
        | C::CrewmateVoicePut { .. }
        | C::CrewmateTranscribe { .. }
        | C::CrewTelegramStatus {}
        | C::PushRegister { .. }
        | C::PushUnregister { .. }
        | C::PushForget { .. }
        | C::MobileInvite { .. }
        | C::MobileInvites {}
        | C::MobileInviteDismiss { .. }
        | C::EngineLimits {}
        | C::CrewGithubStatus {}
        | C::CrewGithubLoginStart { .. }
        | C::CrewGithubLoginPoll {}
        | C::CrewGithubLoginCancel {}
        | C::CrewGithubLogout {}
        | C::CrewGithubAppManifest { .. }
        | C::CrewGithubAppConvert { .. }
        | C::CrewGithubAppStatus {}
        | C::CrewGithubAppRemove {}
        | C::CrewmateActionAnswer { .. }
        | C::CrewmateActionAnswerVoice { .. }
        | C::CrewGithubConnectResume {}
        | C::CrewPause {}
        | C::CrewResume {}
        | C::CrewSettingsGet {}
        | C::CrewPolicyGet { .. }
        | C::CrewValue { .. }
        | C::CrewDigestGet {}
        | C::CrewDigestSet { .. }
        | C::CrewDigestList { .. }
        | C::CrewPolicySet { .. }
        | C::CapabilityList { .. }
        | C::CapabilitySet { .. }
        | C::CrewmateCapabilitySet { .. }
        | C::CapabilityServerSet { .. }
        | C::CapabilityServerDelete { .. }
        | C::CrewDryRun { .. }
        | C::CrewReplays { .. }
        | C::CrewmateRecordingSet { .. }
        | C::CrewEngineLogin { .. }
        | C::CrewEngineAccountAdd { .. }
        | C::CrewEngineAccountRemove { .. }
        | C::CrewEngineStatus { .. }
        | C::CrewPlanUsage { .. }
        | C::CrewRecruitTurn { .. }
        | C::CrewResourcesGet {}
        | C::CrewResourcesSet { .. }
        | C::CrewmateResources { .. }
        | C::MemberList {}
        | C::MemberAdd { .. }
        | C::MemberSet { .. }
        | C::MemberProjectSet { .. }
        | C::MemberRemove { .. }
        | C::MemberAssign { .. }
        | C::MemberPrefs {}
        | C::MemberPrefsSet { .. }
        | C::MemberLeave {}
        | C::MemberDeviceRevoke { .. }
        | C::CrewPresenceSet { .. }
        | C::CrewPresence {}
        | C::InviteCreate { .. }
        | C::InviteList {}
        | C::InviteRenew { .. }
        | C::InviteRevoke { .. }
        | C::CrewSettingsSet { .. } => Route::Refuse("lab hostd does not run crewmates"),
    }
}

/// A lab's answer to one request, or `None` when this binary's own code should answer it
/// (`Route::Local`). `name`/`args` are the wire request, so a forwarded call reaches main exactly as
/// it was sent. `Attach` is handled by the connection ([`Link`]), never here. `agent`: whoever asked the lab is not
/// the person (`mail::power`), and main is told so.
pub(crate) async fn dispatch(
    lab: &Lab,
    agent: bool,
    cmd: &HostCmd,
    name: &str,
    args: &Value,
) -> Option<Result<Value, String>> {
    match route(cmd) {
        Route::Main if agent => Some(lab.call_as_agent(name, args.clone()).await),
        Route::Main => Some(lab.call(name, args.clone()).await),
        Route::Refuse(why) => Some(Err(why.to_string())),
        Route::Local | Route::Attach => None,
    }
}

/// The main daemon this lab follows, and the shared connection to it.
pub struct Lab {
    /// Main's directory: the project registry is read from here, never written.
    main_dir: PathBuf,
    client: Mutex<Option<HostClient>>,
    /// A second connection, named an agent's: what an agent asks of the lab reaches main as an agent's. Main cannot
    /// tell which one (it does not see the lab's callers), so it takes it for one that may not write to anyone.
    for_agents: Mutex<Option<HostClient>>,
}

/// A connection to main whose snapshot is already in the lab's hub, with its pushes buffered since before it.
pub(crate) struct Seeded {
    client: HostClient,
    events: tokio::sync::broadcast::Receiver<crate::client::HostEvent>,
}

async fn forward(client: &HostClient, cmd: &str, args: Value) -> Result<Value, String> {
    client.call(cmd, args).await.map_err(|e| {
        let msg = format!("{e:#}");
        if msg.contains("disconnected") {
            MAIN_DOWN.to_string()
        } else {
            msg
        }
    })
}

/// Why a forwarded call could not reach main.
const MAIN_DOWN: &str = "the main atlas hostd is not reachable (restarting?); the lab keeps trying";

/// What `serve_with` needs before it binds anything: a reachable main hostd and a lab dir that is
/// not main's. `serve_with` seeds the returned connection (`Lab::seed_on`) before it accepts a client,
/// so a lab never answers empty.
pub async fn connect(main_dir: &Path, lab_dir: &Path) -> Result<(Arc<Lab>, HostClient)> {
    let same = |a: &Path, b: &Path| match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    };
    if same(main_dir, lab_dir) {
        // i18n-ignore: developer tool (`atlas hostd --lab`): English like its flags and its tests
        return Err(anyhow!(
            "lab dir must differ from the main hostd dir ({}): the lab never touches main's files",
            main_dir.display()
        ));
    }
    let client = HostClient::connect_dir(main_dir, "lab")
        .await
        .map_err(|e| {
            // i18n-ignore: developer tool (`atlas hostd --lab`): English like its flags and its tests
            anyhow!(
                "no main atlas hostd at {} ({e:#}): start Atlas (or `atlas hostd`) first; the lab \
             follows your real hostd and does not run without it",
                main_dir.display()
            )
        })?;
    let lab = Arc::new(Lab {
        main_dir: main_dir.to_path_buf(),
        client: Mutex::new(Some(client.clone())),
        for_agents: Mutex::new(None),
    });
    Ok((lab, client))
}

impl Lab {
    pub fn main_dir(&self) -> &Path {
        &self.main_dir
    }

    /// Forward one command to main and return its reply (its errors verbatim).
    pub async fn call(&self, cmd: &str, args: Value) -> Result<Value, String> {
        let client = self.client.lock().clone().ok_or(MAIN_DOWN)?;
        forward(&client, cmd, args).await
    }

    /// [`call`](Self::call) for a caller of the lab that is not the person.
    async fn call_as_agent(&self, cmd: &str, args: Value) -> Result<Value, String> {
        let held = self.for_agents.lock().clone();
        let client = match held {
            Some(c) => c,
            None => {
                let c = HostClient::connect_dir(&self.main_dir, "agent:lab")
                    .await
                    .map_err(|_| MAIN_DOWN.to_string())?;
                *self.for_agents.lock() = Some(c.clone());
                c
            }
        };
        let res = forward(&client, cmd, args).await;
        // A main that restarted: the next call connects again.
        if res.as_ref().is_err_and(|e| e == MAIN_DOWN) {
            *self.for_agents.lock() = None;
        }
        res
    }

    /// `(pane_key, cwd)` of main's live terminals that belong to a pane: what the project list
    /// needs to attach agents to projects (the lab owns no terminal itself).
    pub async fn panes(&self) -> Vec<(String, String)> {
        let Ok(list) = self.call("pty_list", json!({})).await else {
            return Vec::new();
        };
        list["ptys"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|p| p["exited"].is_null())
            .filter_map(|p| {
                Some((
                    p["scope"]["pane_key"].as_str()?.to_string(),
                    p["cwd"].as_str()?.to_string(),
                ))
            })
            .collect()
    }

    /// One connection to main, subscribed to its pushes BEFORE the snapshot (what happens meanwhile is buffered, not
    /// lost), then seeded into the lab's hub and made the one `call` forwards through.
    pub(crate) async fn seed_on(&self, hub: &Hub, client: HostClient) -> Result<Seeded> {
        let events = client.events();
        seed(&self.main_dir, hub, &client).await?;
        *self.client.lock() = Some(client.clone());
        Ok(Seeded { client, events })
    }

    /// Follow main's pushes on `first` (already seeded by `serve_with` before it accepted a client, or `None` when that
    /// failed) until the connection drops, then reconnect with a growing pause and seed again.
    pub(crate) async fn follow(self: Arc<Self>, hub: std::sync::Weak<Hub>, first: Option<Seeded>) {
        let mut next = first;
        let mut pause = Duration::from_millis(250);
        loop {
            let Seeded { client, mut events } = match next.take() {
                Some(s) => s,
                None => {
                    let Ok(c) = HostClient::connect_dir(&self.main_dir, "lab").await else {
                        tokio::time::sleep(pause).await;
                        pause = (pause * 2).min(Duration::from_secs(5));
                        if hub.strong_count() == 0 {
                            return;
                        }
                        continue;
                    };
                    let Some(h) = hub.upgrade() else { return };
                    match self.seed_on(&h, c).await {
                        Ok(s) => s,
                        Err(e) => {
                            // i18n-ignore: log
                            eprintln!("hostd lab: could not seed from main: {e:#}");
                            tokio::time::sleep(pause).await;
                            continue;
                        }
                    }
                }
            };
            pause = Duration::from_millis(250);
            loop {
                let ev = match events.recv().await {
                    Ok(ev) => ev,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Missed pushes: the snapshot is the truth again.
                        let Some(h) = hub.upgrade() else { return };
                        let _ = seed(&self.main_dir, &h, &client).await;
                        continue;
                    }
                    Err(_) => break,
                };
                let Some(h) = hub.upgrade() else { return };
                match ev["ev"].as_str() {
                    Some("agent_status") => {
                        if let (Some(pane), Ok(st)) = (
                            ev["pane_key"].as_str(),
                            serde_json::from_value::<AgentStatus>(ev["status"].clone()),
                        ) {
                            h.agents.mirror_status(pane, st);
                        }
                    }
                    Some("agent_approval") => h.agents.mirror_approval((*ev).clone()),
                    Some("agent_approval_done") => h.agents.mirror_approval_done(
                        ev["req"].as_str().unwrap_or_default(),
                        ev["pane_key"].as_str().unwrap_or_default(),
                    ),
                    Some("disconnected") => break,
                    _ => {}
                }
            }
            *self.client.lock() = None;
        }
    }
}

/// Test-only: a pause before the seed of the lab that follows this main dir, so a test can hold the seed open and
/// prove no client is answered meanwhile. Keyed by main dir: other labs in the same test process are not slowed.
#[cfg(test)]
pub(crate) static TEST_SEED_PAUSE: Mutex<Option<(PathBuf, Duration)>> = Mutex::new(None);

/// One `agent_status_all` from main into the lab's own hub.
async fn seed(main_dir: &Path, hub: &Hub, client: &HostClient) -> Result<()> {
    #[cfg(test)]
    {
        let pause = TEST_SEED_PAUSE
            .lock()
            .clone()
            .filter(|(dir, _)| dir == main_dir);
        if let Some((_, d)) = pause {
            tokio::time::sleep(d).await;
        }
    }
    #[cfg(not(test))]
    let _ = main_dir;
    let all = client.call("agent_status_all", json!({})).await?;
    let panes: HashMap<String, AgentStatus> =
        serde_json::from_value(all["panes"].clone()).unwrap_or_default();
    let approvals = all["pending_approvals"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    hub.agents.mirror_all(panes, approvals);
    Ok(())
}

/// A connection's attach state in a lab: its own connection to main, on which the terminals this
/// phone attached are subscribed, so main's `pty_*` pushes can be relayed back to this phone alone
/// and dropping it detaches everything on main. One per phone session (or unix connection).
#[derive(Default)]
pub struct Link {
    client: Option<HostClient>,
}

impl Link {
    /// `pty_attach` on main through this connection's own client; its `pty_*` pushes go to `push`.
    pub async fn attach(&mut self, lab: &Lab, args: Value, push: Out) -> Result<Value, String> {
        if self.client.is_none() {
            let c = HostClient::connect_dir(&lab.main_dir, "lab-attach")
                .await
                .map_err(|_| MAIN_DOWN.to_string())?;
            // Subscribed before the attach: the replay is the first thing main pushes.
            let mut events = c.events();
            tokio::spawn(async move {
                use tokio::sync::broadcast::error::RecvError;
                loop {
                    match events.recv().await {
                        Ok(ev) => {
                            let relay = ev["ev"].as_str().is_some_and(|e| e.starts_with("pty_"));
                            if relay && push.send(ev.to_string()).is_err() {
                                return;
                            }
                            if ev["ev"] == "disconnected" {
                                return;
                            }
                        }
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => return,
                    }
                }
            });
            self.client = Some(c);
        }
        let res = self
            .client
            .as_ref()
            .expect("set above")
            .call("pty_attach", args)
            .await
            .map_err(|e| format!("{e:#}"));
        if res.as_ref().is_err_and(|e| e.contains("disconnected")) {
            self.client = None;
            return Err(MAIN_DOWN.into());
        }
        res
    }

    /// `pty_detach` on main for a terminal this connection attached.
    pub async fn detach(&mut self, args: Value) -> Result<Value, String> {
        let Some(c) = &self.client else {
            return Ok(json!({}));
        };
        c.call("pty_detach", args)
            .await
            .map_err(|e| format!("{e:#}"))
    }
}
