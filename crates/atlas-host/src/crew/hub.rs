//! The crew server's shared state: the store, push tokens, the Telegram bridge, the per-crewmate
//! runners and the waiters a task parks on (an answer to `ask_user`, an action, a GitHub login).
//! `start` brings it up when hostd does: schedulers, triggers, Telegram, approval forwarding, and the
//! recovery of tasks a restart interrupted (`runner::recover`).

use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::json;

use super::audit::{self, Audit};
use super::github::app::{AppService, Routed};
use super::github::{GithubApi, GithubLoginHandle};
use super::store::{self, CrewStore};
use super::telegram::TelegramBridge;
use super::{PushToken, pane, push, runner, triggers};
use crate::server::Hub;

/// What holds a crewmate (`CrewHub::may_start`): the server's kill switch, its group's status, or its own status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Hold {
    /// `crew_pause`: the whole server.
    Server,
    /// `group_pause` (or a group status file that cannot be read): the crewmate's group, by id.
    Group(String),
    /// `crewmate_pause` (or a `status.json` that cannot be read).
    Paused,
    /// `crewmate_archive`.
    Archived,
}

/// The running hub of each hostd dir, for the tests that call a start path (a tick, a trigger) in process.
#[cfg(all(test, unix))]
pub(crate) static TEST_HUBS: Mutex<Vec<(std::path::PathBuf, std::sync::Weak<Hub>)>> =
    Mutex::new(Vec::new());

pub(crate) struct CrewHub {
    pub(crate) store: CrewStore,
    /// The append-only audit (`audit::Audit`): the one writer of every `audit.jsonl`.
    pub(crate) audit: Arc<Audit>,
    pub(crate) dir: std::path::PathBuf,
    /// Live push tokens.
    pub(crate) push_tokens: Mutex<Vec<PushToken>>,
    /// Telegram bridge.
    pub(crate) telegram: Arc<TelegramBridge>,
    /// Runner state per crewmate.
    pub(crate) runners: Arc<runner::RunnerMap>,
    hub_ref: std::sync::OnceLock<std::sync::Weak<Hub>>,
    /// Pending ask_user waiters keyed by ask_id.
    pub(crate) ask_waiters: parking_lot::Mutex<
        std::collections::HashMap<String, tokio::sync::oneshot::Sender<store::AskAnswer>>,
    >,
    /// The server's GitHub App: its key, its installation tokens (`github::app`).
    pub(crate) github_app: Arc<AppService>,
    /// The `GithubApi` the crew uses: the app for a repo it covers, `gh` for any other.
    github_api: Arc<Routed>,
    /// In-progress device-flow login, if any.
    pub(crate) github_login: tokio::sync::Mutex<Option<GithubLoginHandle>>,
    /// Senders that wake when GitHub gets connected (connect_github action kind).
    pub(crate) github_connect_waiters: parking_lot::Mutex<Vec<tokio::sync::oneshot::Sender<()>>>,
    /// Senders for user-input actions keyed by task_id.
    pub(crate) action_waiters:
        parking_lot::Mutex<std::collections::HashMap<String, tokio::sync::oneshot::Sender<String>>>,
    /// The tasks whose card ran out of time (`runner::cards`): set by the wait that ended, taken by the end of the task.
    pub(crate) expired_cards: parking_lot::Mutex<std::collections::HashSet<String>>,
    /// The receivers of the waiters `expect_action` registered, until the runner takes them (`wait_action`).
    parked_rx: parking_lot::Mutex<
        std::collections::HashMap<String, tokio::sync::oneshot::Receiver<String>>,
    >,
    /// The GitHub reply of each running task that came from GitHub, by task id (`runner::reporting`).
    pub(crate) reporters:
        parking_lot::Mutex<std::collections::HashMap<String, runner::ReportingLive>>,
    /// What each running task ran, for the guards (`runner::guard`).
    pub(crate) tape: runner::Tape,
    /// The tool calls of every task, on disk (`crew::journal`).
    pub(crate) journal: super::journal::Journal,
    /// The typed events of every task's run: their numbers, their files, the push (`run_events`).
    pub(crate) runs: super::run_events::RunLog,
    /// The repeated refusals of running tasks (`crew::refusals`).
    pub(crate) refusals: super::refusals::Refusals,
    /// The cursor over what clients are told, and the numbers of it (`sync`).
    pub(crate) sync: super::sync::SyncLog,
    /// The reply of each running task as it is written (`stream`).
    pub(crate) streams: super::stream::Streams,
    /// What needs a person across every crewmate, and what was last pushed about it (`attention`).
    pub(crate) attention: super::attention::Attention,
    pub(crate) merge_ready: super::merge_ready::MergeReady,
    /// The cancel handle of each running engine turn, by task id: `runner::cancel_with` fires it, which
    /// kills the turn's process tree (an engine turn has no pty session to kill).
    pub(crate) turn_cancels: Mutex<std::collections::HashMap<String, super::engine::TurnCancel>>,
    /// The runs of every task's gate (`devenv::gate`): hostd's, so a run goes on and is recorded after its task's turn
    /// ended; `kill_running` ends the runs of a task that is cancelled, paused or out of time.
    pub(crate) gates: super::devenv::gate::Runs,
    /// The kill switch, mirrored from `crew.json` (`paused`): no task runs, no automation fires.
    paused: std::sync::atomic::AtomicBool,
    /// How many agents run at once (`max_agents` in `crew.json`); a task past that waits "server busy".
    pub(crate) agent_slots: Arc<runner::AgentSlots>,
    /// Engines whose sign-in a failed task reported gone (`engine_login`).
    pub(crate) engine_auth: super::engine_login::EngineAuth,
    /// The engine accounts added on this server, their keys and holds (`engine_accounts`, #1266).
    pub(crate) engine_accounts: super::engine_accounts::Accounts,
    /// What each engine said of its plan windows (`plan_usage`, #1267).
    pub(crate) plans: super::plan_usage::Plans,
    /// The last `signed_in` / `needs_signin` / ... answer per engine, for `crew_engine_status` without refresh.
    pub(crate) engine_auth_seen: Mutex<std::collections::HashMap<String, String>>,
    /// Task grants, what each agent was told about its mode, and the wake-up of waiting calls (`approval`).
    pub(crate) approvals: super::approval::State,
    /// The rules hostd enforces in front of the permission mode (`policy`): files it owns under `crew/policy/`.
    pub(crate) policy: super::policy::PolicyStore,
    /// What each isolated crewmate's egress last came to, and when (`egress`).
    pub(crate) egress: super::egress::Last,
    /// Messages being answered beside a crewmate's work (`runner::side`).
    pub(crate) side: super::runner::side::Desk,
    /// Where hostd listens for each crewmate that runs in its own network namespace (`gateway`).
    pub(crate) gateways: super::gateway::Gateways,
    /// The container daemons hostd keeps up (`containers`).
    pub(crate) containers: super::containers::Containers,
    /// The isolated crewmates (id to engine) whose codex or opencode does not run in a directory hostd owns (`engine::sealed_home`): what `info`
    /// and the crewmate list say, so an upgrade never keeps codex on the A3 rules without a reason on screen.
    pub(crate) unsealed: parking_lot::Mutex<std::collections::BTreeMap<String, String>>,
    /// One transcription at a time on this daemon: the engine uses every core, and two at once would each take twice as
    /// long (`voice`). Per daemon, not per process: a test runs many daemons in one process, and one that is
    /// transcribing must not make another's preview "busy".
    pub(crate) voice_engine: tokio::sync::Semaphore,
    /// What the notifier holds, counts and has pushed (`notify`).
    pub(crate) notifier: super::notify::Notifier,
    /// The dev environment of each running task whose repository has a profile (`devenv`).
    pub(crate) devenv: super::devenv::Devenv,
    /// Whether the spawn helper can say which task a hook connection belongs to (`hook_binding`, #951).
    pub(crate) hook_binding: super::hook_binding::Binder,
    /// The hook token of each running task of a crewmate that is not its own Linux user (`task_hooks`, #1091).
    pub(crate) task_hooks: super::task_hooks::TaskHooks,
    /// What a live upgrade does to the tasks in flight (`runner::handoff`).
    pub(crate) handoff: runner::handoff::Handoff,
    /// The counters of today per crewmate and the wall time of running tasks (`budget`).
    pub(crate) budget: super::budget::Ledger,
    /// The live secret leases (`secrets`): memory only.
    pub(crate) secrets: super::secrets::Broker,
    /// The wake-up of each task that waits for a task it delegated (`delegation`, `runner::delegated`).
    pub(crate) delegations: super::delegation::Wakes,
    /// Who delegated what, and the lock that makes one delegator's calls take turns.
    pub(crate) delegation_book: super::delegation::Book,
    /// The registry of external MCP servers and the grants that say who may use what (`capability`): files under
    /// `<hostd dir>/capabilities/`.
    pub(crate) capabilities: super::capability::CapabilityStore,
    /// The outbound AG-UI endpoint: its tokens, its listener, what each token is using (`agui::serve`).
    pub(crate) agui: Arc<super::agui::serve::Agui>,
    /// Set on the scratch hub of a dry run (`dry_run`), never on a live one: the recorded turn its engine plays and the
    /// steps it reports.
    dry: std::sync::OnceLock<Arc<super::dry_run::Session>>,
    /// Organization memory: the records of every scope and their write policy (`knowledge`).
    pub(crate) knowledge: super::knowledge::Knowledge,
    /// What the last reply summary of each engine came to (`runner::summary`), for `crew_settings_get`.
    pub(crate) summaries: runner::SummaryHealth,
    /// The people of this server and their roles (`members`): `<hostd dir>/members/`. Empty on a server that never added one.
    pub(crate) members: super::members::Members,
    /// What waits for which people, and who answered what first (`routing`).
    pub(crate) routing: super::routing::Routing,
    /// Who has a crewmate's chat open and who is typing (`presence`).
    pub(crate) presence: super::presence::Presence,
}

impl CrewHub {
    pub(crate) fn new(
        dir: &std::path::Path,
        isolation: Option<super::spawn::layout::Setup>,
        isolation_fault: Option<String>,
    ) -> Arc<Self> {
        let push_tokens = push::load_tokens(dir);
        let store = CrewStore::new(dir)
            .with_isolation(isolation)
            .with_isolation_fault(isolation_fault);
        let settings = store.load_crew_settings();
        let (paused, max_agents) = (settings.paused, settings.max_agents);
        let telegram = Arc::new(TelegramBridge::new(dir.to_path_buf()));
        let audit = Arc::new(Audit::new(dir));
        let github_app = Arc::new(AppService::new(dir, audit.clone()));
        Arc::new(Self {
            store,
            github_api: Arc::new(Routed::new(github_app.clone(), audit.clone())),
            github_app,
            audit,
            dir: dir.to_path_buf(),
            push_tokens: Mutex::new(push_tokens),
            telegram,
            runners: Arc::new(runner::RunnerMap::new()),
            hub_ref: std::sync::OnceLock::new(),
            ask_waiters: parking_lot::Mutex::new(std::collections::HashMap::new()),
            github_login: tokio::sync::Mutex::new(None),
            github_connect_waiters: parking_lot::Mutex::new(vec![]),
            action_waiters: parking_lot::Mutex::new(std::collections::HashMap::new()),
            parked_rx: parking_lot::Mutex::new(std::collections::HashMap::new()),
            expired_cards: Default::default(),
            reporters: parking_lot::Mutex::new(std::collections::HashMap::new()),
            tape: runner::Tape::default(),
            journal: Default::default(),
            runs: Default::default(),
            refusals: Default::default(),
            streams: Default::default(),
            sync: Default::default(),
            attention: Default::default(),
            merge_ready: Default::default(),
            turn_cancels: Mutex::new(std::collections::HashMap::new()),
            gates: Default::default(),
            paused: std::sync::atomic::AtomicBool::new(paused),
            agent_slots: runner::AgentSlots::new(max_agents),
            engine_auth: Default::default(),
            engine_accounts: super::engine_accounts::Accounts::new(dir),
            plans: super::plan_usage::Plans::new(dir),
            engine_auth_seen: Mutex::new(std::collections::HashMap::new()),
            approvals: Default::default(),
            policy: super::policy::PolicyStore::new(dir),
            egress: super::egress::Last::default(),
            side: Default::default(),
            gateways: super::gateway::Gateways::default(),
            containers: super::containers::Containers::default(),
            unsealed: Default::default(),
            voice_engine: tokio::sync::Semaphore::new(1),
            notifier: Default::default(),
            devenv: Default::default(),
            hook_binding: Default::default(),
            task_hooks: Default::default(),
            handoff: Default::default(),
            budget: Default::default(),
            secrets: Default::default(),
            delegations: Default::default(),
            delegation_book: Default::default(),
            capabilities: super::capability::CapabilityStore::new(dir),
            agui: Arc::new(super::agui::serve::Agui::new(dir)),
            dry: std::sync::OnceLock::new(),
            knowledge: super::knowledge::Knowledge::new(dir),
            summaries: Default::default(),
            members: super::members::Members::new(dir),
            routing: Default::default(),
            presence: Default::default(),
        })
    }

    /// Give a hub that was never started (the scratch hub of a dry run) its back reference, which the runner needs to
    /// run a task. `start` does the same for a live one, and then goes on to start everything else.
    pub(crate) fn attach(&self, hub: std::sync::Weak<Hub>) {
        let _ = self.hub_ref.set(hub);
    }

    /// The dry run this hub is, if it is one.
    pub(crate) fn dry_run(&self) -> Option<&Arc<super::dry_run::Session>> {
        self.dry.get()
    }

    pub(crate) fn set_dry_run(&self, session: Arc<super::dry_run::Session>) {
        let _ = self.dry.set(session);
    }

    /// Whether the kill switch is on. Every path that would start a task or fire an automation asks.
    pub(crate) fn is_paused(&self) -> bool {
        self.paused.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The one question every path that starts work asks (a queued task, a routine, an interval or
    /// schedule trigger, a webhook, a GitHub event, a watched file, a service, a crewmate chain, a restart's
    /// recovery): may this crewmate start something now? `Ok` when nothing holds it. Otherwise the answer
    /// names what does, in this order: the server's kill switch (`crew_pause`), then the crewmate's group
    /// (`group_pause`), then the crewmate's own status (`crewmate_pause`, `crewmate_archive`). So a crewmate
    /// whose own status is `active` is still held by a paused group, and `crewmate_resume` does not lift it.
    pub(crate) fn may_start(&self, crewmate_id: &str) -> Result<(), Hold> {
        if self.is_paused() {
            return Err(Hold::Server);
        }
        if let Some(group) = self.store.group_holding(crewmate_id) {
            return Err(Hold::Group(group));
        }
        match self.store.crewmate_status(crewmate_id) {
            store::Status::Active => Ok(()),
            store::Status::Paused => Err(Hold::Paused),
            store::Status::Archived => Err(Hold::Archived),
        }
    }

    /// Whether this crewmate takes no tasks at all: `crewmate_task` says `crew.crewmate.archived`.
    pub(crate) fn is_archived(&self, crewmate_id: &str) -> bool {
        self.store.crewmate_status(crewmate_id) == store::Status::Archived
    }

    /// Flip the kill switch (`crew_pause` / `crew_resume`), store it in `crew.json` and tell the
    /// clients. Pausing cancels every running task (`cancelled`, error "paused") and keeps the
    /// queues; resuming starts them. Doing either twice changes nothing.
    pub(crate) fn set_paused(&self, hub: &Hub, paused: bool) -> Result<(), String> {
        // An unreadable crew.json holds the crew paused. Pausing again is safe to write; resuming is the
        // user's explicit decision to leave that state: keep the old bytes aside and start from a clean file.
        self.store
            .recover_crew_settings()
            .map_err(|e| format!("recover_crew_settings: {e}"))?;
        let mut settings = self.store.load_crew_settings();
        settings.paused = paused;
        self.store
            .save_crew_settings(&settings)
            .map_err(|e| format!("save_crew_settings: {e}"))?;
        let was = self
            .paused
            .swap(paused, std::sync::atomic::Ordering::SeqCst);
        if paused {
            runner::cancel_all(hub, "paused");
        } else if was {
            runner::resume_all(hub);
        }
        if was != paused {
            self.audit
                .record(None, if paused { "paused" } else { "resumed" }, json!({}));
        }
        hub.broadcast(super::events::crew_paused(paused));
        Ok(())
    }

    /// hostd's hook server is on `port` now (it moved to the fixed one): every endpoint file hostd wrote for its agents names it.
    #[cfg(unix)]
    pub(crate) fn hook_port_moved(&self, port: u16) {
        self.task_hooks.republish(&self.store, port);
        runner::isolation::move_hook_port(&self.store, port);
    }

    pub(crate) fn start(self: &Arc<Self>, hub: std::sync::Weak<Hub>) {
        let _ = self.hub_ref.set(hub.clone());
        // Telegram, the triggers and the clients can make a task from here on, and recovery runs at the end of this start (later
        // still when services are stopped first): what they make waits in the queue until recovery has looked at the store.
        self.handoff.begin_hold();
        // A crewmate left with containers on by a build that offered them before the containers unit, on a server that has no unit,
        // has them off, with a line, so none of its tasks fails on it.
        super::containers::clear_unavailable(&self.store, &self.audit);
        #[cfg(all(test, unix))]
        TEST_HUBS.lock().push((self.dir.clone(), hub.clone()));
        // Uploads abandoned before this start (an app killed mid-send) are thrown away now, not at the next
        // upload of their crewmate, which may never come.
        super::attachments::sweep_stale_uploads(&self.store);
        // The folder of a crewmate whose delete was cut short by a crash: removed off the async runtime, a big one
        // takes a while.
        let hub_crew = self.clone();
        std::thread::spawn(move || hub_crew.store.sweep_deleted());
        super::voice::sweep_at_start(&self.dir);
        self.telegram.set_hub(hub.clone());
        self.telegram.clone().start();
        // The routines of a crewmate saved before triggers took over are schedule triggers from here on: the one
        // scheduler (`triggers::start`) is the only ticker.
        triggers::migrate_routines(&self.store, &self.audit);
        triggers::start(hub.clone());
        tokio::spawn(crate::crew::merge_ready::run(hub.clone()));
        // A wait the last process left open is over: close its record, remember the call (`approval_records`).
        self.approvals
            .set_interrupted(super::approval_records::sweep_at_start(self));
        audit::observe(hub.clone());
        // The interval's first tick is at once and is the start apply of every isolated crewmate; a test's hostd would apply
        // one behind the test's back (an extra `egress_applied`, rules nobody set), so tests call `egress::tick` themselves.
        #[cfg(not(test))]
        super::egress::start(hub.clone());
        // No crewmate holds a slot of the machine's heavy queue past its limit (#710).
        #[cfg(all(unix, not(test)))]
        super::heavy_guard::start(hub.clone());
        // A server with isolation holds the capture proxy's ports for as long as hostd runs: no crewmate can bind one
        // (tests run many hostds in one machine and bind on demand instead).
        #[cfg(all(unix, not(test)))]
        if self.store.isolation().is_some() {
            let holders = super::capture::guard::SystemHolders(
                self.store
                    .isolation()
                    .map(|s| super::spawn::client::Client::at(&s.socket)),
            );
            super::capture::guard::reserve_ports(Arc::new(holders), Some(self.audit.clone()));
            // Crewmates in their own network namespace report to hostd on their gateway address.
            self.gateways.restore(&self.store, &self.audit);
        }
        runner::observe_tape(hub.clone());
        forward_approvals(hub.clone());
        super::notify::start(hub.clone());
        super::presence::start(hub.clone());
        #[cfg(not(test))]
        super::plan_usage::start(hub.clone());
        super::members::invites::start(hub.clone());
        super::digest::job::start(hub.clone());
        self.agui.start(hub.clone());
        if let Some(hub_arc) = hub.upgrade() {
            // A gate a previous hostd was running ends with it: its task's review must not say "running" for ever.
            super::devenv::gate::recover(&hub_arc);
            // A codex home the last version never made is made now (the root helper provisions it again), before any
            // task asks whether codex may run unattended.
            let for_codex = hub_arc.clone();
            tokio::task::spawn_blocking(move || super::engine::sealed_home::repair(&for_codex));
            // The stacks a previous hostd left running are stopped before any task comes back: a resumed one starts
            // its services again, on ports the old stack would still hold.
            super::devenv::hold_ended(&hub_arc);
            if super::devenv::has_leftovers(&hub_arc) {
                tokio::spawn(async move {
                    super::devenv::sweep(&hub_arc).await;
                    // The holds of suspended tasks first: a recovered task of a crewmate with one tree must not start before them.
                    runner::suspend::reopen_all(&hub_arc);
                    runner::handoff::recover_when_free(&hub_arc);
                });
            } else {
                runner::suspend::reopen_all(&hub_arc);
                runner::handoff::recover_when_free(&hub_arc);
            }
        }
    }

    /// The GitHub API the crew uses: the one place that chooses between the GitHub App (a repo an installation
    /// covers) and the `gh` CLI as the crew user (everything else, and every server without an app). A fake under test.
    pub(crate) fn github(&self) -> Arc<dyn GithubApi> {
        #[cfg(test)]
        if let Some(api) = super::github::TEST_GITHUB_API.lock().clone() {
            return api;
        }
        self.github_api.clone()
    }

    /// Whether anyone can answer a crewmate's tool prompt right now: a linked Telegram chat, a
    /// desktop client connected, or a phone connected. A registered push token is not one: it only
    /// says where to notify, and with the phone offline nobody would ever answer (the prompt would
    /// hold the task for its whole 30 minutes).
    pub(crate) fn can_answer_crewmate_pane(&self) -> bool {
        if self.telegram.has_linked_chat() {
            return true;
        }
        self.hub_arc().is_some_and(|h| {
            !h.subscribers.lock().is_empty() || !h.mobile.live_node_ids().is_empty()
        })
    }

    /// `push_register` from `node_id`: the paired phone that sent it (a `phone:<node>` connection),
    /// or `""` for a client that is not a phone (a crew server only hears the Mac's relay). The node
    /// id is what lets revoking that phone take its tokens, and lets a connected phone be left out
    /// of a push (`mobile.live_node_ids`). The same token registered again replaces its entry.
    pub(crate) fn register_token(&self, node_id: &str, token: &str, platform: &str, grant: String) {
        let mut tokens = self.push_tokens.lock();
        tokens.retain(|t| t.token != token);
        tokens.push(push::new_token(node_id, token, platform, grant));
        push::save_tokens(&self.dir, &tokens);
    }

    /// `push_unregister`.
    pub(crate) fn unregister_token(&self, token: &str) {
        let mut tokens = self.push_tokens.lock();
        tokens.retain(|t| t.token != token);
        push::save_tokens(&self.dir, &tokens);
    }

    /// Drop all push tokens for a revoked device.
    pub(crate) fn revoke_device_tokens(&self, node_id: &str) {
        let mut tokens = self.push_tokens.lock();
        tokens.retain(|t| t.node_id != node_id);
        push::save_tokens(&self.dir, &tokens);
    }

    /// Drop the tokens the relay will never accept again (it answered 403 or 410).
    pub(crate) fn drop_tokens(&self, expired: &[String]) {
        let mut tokens = self.push_tokens.lock();
        tokens.retain(|t| !expired.contains(&t.token));
        push::save_tokens(&self.dir, &tokens);
    }

    pub(crate) fn hub_arc(&self) -> Option<Arc<Hub>> {
        self.hub_ref.get()?.upgrade()
    }

    /// Whether an `ask_user` call is blocked on this question right now.
    pub(crate) fn ask_waiting(&self, ask_id: &str) -> bool {
        self.ask_waiters
            .lock()
            .get(ask_id)
            .is_some_and(|tx| !tx.is_closed())
    }

    /// Wake a blocked ask_user call with its answer. Returns true only if the call took it.
    pub(crate) fn answer_ask(&self, ask_id: &str, answer: store::AskAnswer) -> bool {
        self.ask_waiters
            .lock()
            .remove(ask_id)
            .is_some_and(|tx| tx.send(answer).is_ok())
    }

    /// Register a waiter for an ask_user call; returns a receiver to await.
    pub(crate) fn wait_ask(
        &self,
        ask_id: String,
    ) -> tokio::sync::oneshot::Receiver<store::AskAnswer> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.ask_waiters.lock().insert(ask_id, tx);
        rx
    }

    /// Signal all connect_github waiters that GitHub is now connected.
    pub(crate) fn notify_github_connected(&self) {
        let waiters: Vec<_> = std::mem::take(&mut *self.github_connect_waiters.lock());
        for tx in waiters {
            let _ = tx.send(());
        }
    }

    /// Register a one-shot waiter for a user-input action; returns the receiver. The one `expect_action` registered
    /// for the card, when there is one: an answer that came in before the runner got here is in it.
    pub(crate) fn wait_action(&self, task_id: String) -> tokio::sync::oneshot::Receiver<String> {
        if let Some(rx) = self.parked_rx.lock().remove(&task_id) {
            return rx;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.action_waiters.lock().insert(task_id, tx);
        rx
    }

    /// Be ready for the answer to the card of `task_id` before the card can be seen (a client that sees it answers
    /// at once): the runner takes the waiter with `wait_action` when it gets to waiting. A task that is already
    /// waited on (it registered itself) keeps that waiter.
    pub(crate) fn expect_action(&self, task_id: &str) {
        if self.action_waiting(task_id) {
            return;
        }
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.action_waiters.lock().insert(task_id.to_string(), tx);
        self.parked_rx.lock().insert(task_id.to_string(), rx);
    }

    /// Whether a runner is waiting for an answer to this task's action right now (so an answer would be read).
    pub(crate) fn action_waiting(&self, task_id: &str) -> bool {
        self.action_waiters
            .lock()
            .get(task_id)
            .is_some_and(|tx| !tx.is_closed())
    }

    /// Deliver an answer to a waiting user-input action. Returns true only if a runner took it.
    pub(crate) fn answer_action(&self, task_id: &str, value: String) -> bool {
        self.action_waiters
            .lock()
            .remove(task_id)
            .is_some_and(|tx| tx.send(value).is_ok())
    }

    /// Cancel a waiting user-input action (drops the sender → receiver gets Err).
    pub(crate) fn cancel_action(&self, task_id: &str) {
        self.parked_rx.lock().remove(task_id);
        self.action_waiters.lock().remove(task_id);
    }
}

/// Report an approval a crewmate's agent is waiting for (`notify`: Telegram with its buttons, and the phones that are
/// not connected), as agent events arrive. Runs until hostd stops.
fn forward_approvals(hub_w: std::sync::Weak<Hub>) {
    tokio::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        let Some(h) = hub_w.upgrade() else { return };
        let mut rx = h.agents.subscribe();
        loop {
            let ev = match rx.recv().await {
                Ok(v) => v,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => return,
            };
            // A call a person answered: the chats that were shown it learn who was first (`routing::settled`).
            if ev["ev"] == "agent_approval_done" {
                if ev["source"] == "person"
                    && let (Some(req), Some(by)) = (ev["req"].as_str(), ev["by"].as_str())
                    && let Some(h) = hub_w.upgrade()
                {
                    super::routing::settled(&h, req, by, None);
                }
                continue;
            }
            if ev["ev"] != "agent_approval" {
                continue;
            }
            let pane = match ev["pane_key"].as_str() {
                Some(p) if pane::is_crewmate_pane(p) => p.to_string(),
                _ => continue,
            };
            let Some(h) = hub_w.upgrade() else { return };
            let crewmate_id = pane::crewmate_id(&pane).unwrap_or("");
            let crewmate_name = h
                .crew
                .store
                .load_crewmate(crewmate_id)
                .ok()
                .map(|b| b.name)
                .unwrap_or_default();
            let req = ev["req"].as_str().unwrap_or_default();
            super::notify::notify(
                &h,
                super::notify::Report::approval(
                    crewmate_id,
                    &crewmate_name,
                    pane::task_id(&pane, crewmate_id).unwrap_or_default(),
                    &super::notify::Approval {
                        tool: ev["tool_name"].as_str().unwrap_or("?"),
                        input: &ev["tool_input"],
                        omitted: crate::agents::omitted(&ev, "tool_input_omitted"),
                        req,
                        action_hash: ev["action_hash"].as_str().unwrap_or_default(),
                    },
                ),
            );
        }
    });
}
