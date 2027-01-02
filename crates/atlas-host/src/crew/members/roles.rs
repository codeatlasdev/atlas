//! The roles of a crew server and the one table that says what each may do (#1254).
//!
//! A command needs one [`Ability`]; an ability needs a minimum [`Role`]. [`ability_of`] is an exhaustive `match` over
//! every [`HostCmd`], so a new command without a decision does not compile. Everything else is derived from the two
//! tables: hostd's refusal ([`super::authorize`]), the `roles` of `member_list` (what Desktop's People screen and the
//! join sheet word as "can" and "cannot") and the push ceiling of a viewer.
//!
//! Design: `docs/architecture/crew-autonomous-organizations/crew-members.md`.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::crew::store::{Mode, TaskAction};
use crate::mobile::Scope;
use crate::protocol::HostCmd;

/// What a person on a crew server is. Ordered: each role may do everything the ones before it may.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Reads: crewmates, tasks, usage, the audit.
    Viewer,
    /// Starts and cancels tasks and answers cards and approvals, within what the owner allows.
    Operator,
    /// Everything, and the only one who changes rules, budgets, secrets, bypass, settings and members.
    Owner,
}

impl Role {
    pub const ALL: [Role; 3] = [Role::Owner, Role::Operator, Role::Viewer];

    /// The wire name.
    pub fn name(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Operator => "operator",
            Role::Owner => "owner",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.name() == s)
    }

    /// The phone scopes a role may hold at most: a viewer's phone is pushed nothing that needs `approve` (a call's input)
    /// or a terminal, an operator's never a terminal (a terminal of a crew server is the crew user's shell).
    pub fn ceiling(self) -> &'static [Scope] {
        match self {
            Role::Viewer => &[Scope::Read],
            Role::Operator => &[Scope::Read, Scope::Act, Scope::Approve],
            Role::Owner => &crate::mobile::ALL_SCOPES,
        }
    }
}

/// What a command needs. The names are wire names (`member_list.abilities`): clients word them, hostd does not translate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ability {
    /// Look: crewmates, tasks, replies, usage, the audit, the rules as they stand.
    See,
    /// Start a task, attach to it, follow it up, cancel it, run an automation once.
    Task,
    /// Answer a question, a card or a held call (not what a rail holds, not a secret, not a budget).
    Answer,
    /// Switch a crewmate between asking and editing without asking.
    Mode,
    /// Answer what a rail or one of Atlas's guards holds.
    Rails,
    /// Change the rules a crewmate works under: policy, tool grants, delegation, what the crew remembers.
    Policy,
    /// Change a budget or raise it for the day.
    Budgets,
    /// Give, revoke or move a secret.
    Secrets,
    /// Allow Bypass, or put a crewmate in it.
    Bypass,
    /// Change the server: limits, Telegram, voice, GitHub, engine sign-in, the AG-UI endpoint, the audit.
    Settings,
    /// Make, edit, pause or delete crewmates, groups, teams, automations and what they know.
    Crew,
    /// Add, change and remove members, and the devices that are theirs.
    Members,
    /// Merge the crew's pull requests.
    Merge,
    /// The computer itself: terminals, files, commands, updates, the other crew servers.
    Computer,
}

impl Ability {
    pub const ALL: [Ability; 14] = [
        Ability::See,
        Ability::Task,
        Ability::Answer,
        Ability::Mode,
        Ability::Rails,
        Ability::Policy,
        Ability::Budgets,
        Ability::Secrets,
        Ability::Bypass,
        Ability::Settings,
        Ability::Crew,
        Ability::Members,
        Ability::Merge,
        Ability::Computer,
    ];

    /// The wire name.
    pub fn name(self) -> &'static str {
        match self {
            Ability::See => "see",
            Ability::Task => "task",
            Ability::Answer => "answer",
            Ability::Mode => "mode",
            Ability::Rails => "rails",
            Ability::Policy => "policy",
            Ability::Budgets => "budgets",
            Ability::Secrets => "secrets",
            Ability::Bypass => "bypass",
            Ability::Settings => "settings",
            Ability::Crew => "crew",
            Ability::Members => "members",
            Ability::Merge => "merge",
            Ability::Computer => "computer",
        }
    }

    /// The least role that may.
    pub fn min_role(self) -> Role {
        match self {
            Ability::See => Role::Viewer,
            Ability::Task | Ability::Answer | Ability::Mode => Role::Operator,
            Ability::Rails
            | Ability::Policy
            | Ability::Budgets
            | Ability::Secrets
            | Ability::Bypass
            | Ability::Settings
            | Ability::Crew
            | Ability::Members
            | Ability::Merge
            | Ability::Computer => Role::Owner,
        }
    }

    /// The English words of the refusal ("to <phrase> you need ..."). Clients word it themselves from `name`.
    pub fn phrase(self) -> &'static str {
        match self {
            Ability::See => "see this crew",
            Ability::Task => "send or cancel tasks",
            Ability::Answer => "answer cards and approvals",
            Ability::Mode => "switch a crewmate between asking and editing without asking",
            Ability::Rails => "answer what a rail or a guard holds",
            Ability::Policy => "change the rules a crewmate works under",
            Ability::Budgets => "change or raise a budget",
            Ability::Secrets => "manage secrets",
            Ability::Bypass => "allow Bypass",
            Ability::Settings => "change the server's settings",
            Ability::Crew => "manage crewmates, groups and automations",
            Ability::Members => "manage members and their devices",
            Ability::Merge => "merge pull requests",
            Ability::Computer => "use the server's terminals, files and updates",
        }
    }
}

/// Whether `mode` (as written on the wire) is one that runs without asking.
fn bypassing(mode: Option<&str>) -> bool {
    mode.is_some_and(|m| Mode::parse(m).is_ok_and(|m| m == Mode::Bypass))
}

/// The ability `cmd` needs. Exhaustive on purpose: a command added to [`HostCmd`] must be placed here.
pub fn ability_of(cmd: &HostCmd) -> Ability {
    use HostCmd as C;
    match cmd {
        C::Info {} // Looking.
        | C::AtlasUpdateCheck {}
        | C::PtyList {}
        | C::PtyInfo { .. }
        | C::AgentStatusAll {}
        | C::AgentIntegrations {}
        | C::AgentTree { .. }
        | C::AgentHistory { .. }
        | C::AgentsOverview { .. }
        | C::WorktreeList { .. }
        | C::ProjectList {}
        | C::ProjectDetail { .. }
        | C::ProjectLogs { .. }
        | C::GitStatus { .. }
        | C::GitDiff { .. }
        | C::MobileInvites {}
        | C::CrewmateList {}
        | C::GroupList {}
        | C::GroupInstructions { .. }
        | C::GroupSecrets { .. }
        | C::KnowledgeList { .. }
        | C::CrewmateTasks { .. }
        | C::CrewmateAttachment { .. }
        | C::CrewmateMemory { .. }
        | C::CrewmateSecrets { .. }
        | C::CrewmateUsage { .. }
        | C::CrewmateAudit { .. }
        | C::CrewAudit { .. }
        | C::CrewAuditVerify { .. }
        | C::CrewAuditHead { .. }
        | C::CrewAuditKey {}
        | C::CrewValue { .. }
        | C::CrewDigestGet {}
        | C::CrewDigestList { .. }
        | C::CrewDryRun { .. }
        | C::CrewReplays { .. }
        | C::CrewTelegramStatus {}
        | C::MemberPrefs {}
        | C::MemberPrefsSet { .. }
        | C::CrewVoiceStatus {}
        | C::EngineLimits {}
        | C::CrewGithubStatus {}
        | C::CrewGithubLoginPoll {}
        | C::CrewToolchainStatus {}
        | C::CrewSettingsGet {}
        | C::CrewResourcesGet {}
        | C::CrewmateResources { .. }
        | C::CrewAttention {}
        | C::CrewPrsReady {}
        | C::CapabilityList { .. }
        | C::CrewRunSince { .. }
        | C::CrewTextSince { .. }
        | C::CrewSync { .. }
        | C::CrewAguiEngineGet { .. }
        | C::CrewAguiGet {}
        | C::CrewPolicyGet { .. }
        | C::CrewEngineStatus { .. }
        | C::CrewPlanUsage { .. }
        // A phone's own push registration is how it hears about what it may see.
        | C::PushRegister { .. }
        | C::PushUnregister { .. }
        | C::PushWants { .. }
        // The People screen (#1314): every member reads the people, leaves, and gives back a device of their own. What is
        // theirs to do is decided in `handlers`, by who asks; none of it widens anyone's reach.
        | C::MemberList {}
        | C::MemberLeave {}
        | C::MemberDeviceRevoke { .. }
        // Who has a chat open: a viewer looks at the crew too.
        | C::CrewPresenceSet { .. }
        | C::CrewPresence {} => Ability::See,

        // Work.
        C::CrewPrsMerge { .. } => Ability::Merge,

        C::CrewmateTask { .. }
        | C::CrewSend { .. }
        | C::CrewmateAttachmentPut { .. }
        | C::CrewmateCancel { .. }
        | C::CrewAttentionDismiss { .. }
        | C::CrewTaskUnblock { .. }
        | C::CrewmateNotifyAgain { .. }
        | C::CrewmateTriggerRun { .. } => Ability::Task,

        // Answers. What a particular card or call needs on top is decided where it is known (`card_ability`, `check_approve`).
        C::AgentApprove { .. }
        | C::AgentApproveVoice { .. }
        | C::AgentApprovalInput { .. }
        | C::CrewmateAnswer { .. }
        | C::CrewmateActionAnswer { .. }
        | C::CrewmateActionAnswerVoice { .. } => Ability::Answer,

        // The mode: Ask and Edits are an operator's, anything that runs without asking is not.
        C::CrewmateSetApproval { mode, .. } => {
            if bypassing(Some(mode)) {
                Ability::Bypass
            } else {
                Ability::Mode
            }
        }

        C::CrewmateBudgetRaise { .. } => Ability::Budgets,

        C::CrewmateSecretSet { .. }
        | C::CrewSecretRevoke { .. }
        | C::CrewSecretRestore { .. }
        | C::CrewSecretModeSet { .. }
        | C::GroupSecretSet { .. }
        | C::GroupSecretDelete { .. } => Ability::Secrets,

        C::CrewPolicySet { .. }
        | C::CapabilitySet { .. }
        | C::CrewmateCapabilitySet { .. }
        | C::CapabilityServerSet { .. }
        | C::CapabilityServerDelete { .. }
        | C::CrewmateOrgAllowDelegation { .. }
        | C::KnowledgePolicySet { .. } => Ability::Policy,

        C::CrewSettingsSet {
            default_approval,
            allow_bypass,
            ..
        } => {
            if bypassing(default_approval.as_deref()) || *allow_bypass == Some(true) {
                Ability::Bypass
            } else {
                Ability::Settings
            }
        }
        C::GroupDefaultsSet { defaults, .. } => {
            if defaults.mode.is_some_and(|m| m == Mode::Bypass) {
                Ability::Bypass
            } else {
                Ability::Crew
            }
        }
        C::CrewmateCreate { approval, mode, .. } => {
            if bypassing(mode.as_deref().or(approval.as_deref())) {
                Ability::Bypass
            } else {
                Ability::Crew
            }
        }
        C::CrewmateUpdate { approval, .. } => {
            if bypassing(approval.as_deref()) {
                Ability::Bypass
            } else {
                Ability::Crew
            }
        }

        C::CrewResourcesSet { .. }
        | C::CrewmateLimitsSet { .. }
        | C::CrewTelegramSet { .. }
        | C::CrewTelegramLink { .. }
        | C::CrewVoiceSet { .. }
        | C::CrewmateVoicePut { .. }
        | C::CrewmateTranscribe { .. }
        | C::CrewGithubLoginStart { .. }
        | C::CrewGithubLoginCancel {}
        | C::CrewGithubLogout {}
        | C::CrewGithubConnectResume {}
        | C::CrewGithubAppManifest { .. }
        | C::CrewGithubAppConvert { .. }
        | C::CrewGithubAppStatus {}
        | C::CrewGithubAppRemove {}
        | C::CrewToolchainRecord { .. }
        | C::CrewEngineLogin { .. }
        | C::CrewEngineAccountAdd { .. }
        | C::CrewEngineAccountRemove { .. }
        | C::CrewDigestSet { .. }
        | C::CrewmateRecordingSet { .. }
        | C::CrewAuditAccept { .. }
        | C::CrewAguiEngineSet { .. }
        | C::CrewAguiSet { .. }
        | C::CrewAguiTokenCreate { .. }
        | C::CrewAguiTokenRevoke { .. } => Ability::Settings,

        C::CrewmateDelete { .. }
        | C::CrewmatePause { .. }
        | C::CrewmateResume { .. }
        | C::CrewmateArchive { .. }
        | C::CrewmateMemorySet { .. }
        | C::CrewmateMemoryArchive { .. }
        | C::CrewmateRoutineSet { .. }
        | C::CrewmateTriggersSet { .. }
        | C::CrewmatePrWatch { .. }
        | C::CrewmateSetGroup { .. }
        | C::CrewmateSetFirstMate { .. }
        | C::GroupCreate { .. }
        | C::GroupUpdate { .. }
        | C::GroupDelete { .. }
        | C::GroupPause { .. }
        | C::GroupResume { .. }
        | C::GroupInstructionsSet { .. }
        | C::TeamCreate { .. }
        | C::TeamUpdate { .. }
        | C::TeamDelete { .. }
        | C::CrewmateOrgSet { .. }
        | C::KnowledgeAdd { .. }
        | C::KnowledgeUpdate { .. }
        | C::KnowledgeDecide { .. }
        | C::CrewRecruitTurn { .. }
        | C::CrewPause {}
        | C::CrewResume {} => Ability::Crew,

        C::MobilePairStart {}
        | C::MobileDevices {}
        | C::MobileRevoke { .. }
        | C::MobileSetScopes { .. }
        | C::MobileRename { .. }
        | C::MobileActivity { .. }
        | C::MobileInvite { .. }
        | C::MobileInviteDismiss { .. }
        | C::PushForget { .. }
        | C::MemberAdd { .. }
        | C::MemberSet { .. }
        | C::MemberProjectSet { .. }
        | C::MemberRemove { .. }
        | C::MemberAssign { .. }
        | C::InviteCreate { .. }
        | C::InviteList {}
        | C::InviteRenew { .. }
        | C::InviteRevoke { .. } => Ability::Members,

        C::PtyCreate(..)
        | C::PtyAttach { .. }
        | C::PtyAttachRaw { .. }
        | C::PtyDetach { .. }
        | C::PtyWrite { .. }
        | C::PaneFilePut { .. }
        | C::PtyResize { .. }
        | C::PtySignal { .. }
        | C::PtyKill { .. }
        | C::PtyRunning { .. }
        | C::PtyClose { .. }
        | C::PtyRestore { .. }
        // A project chat runs the person's agent on their machine, as a terminal does.
        | C::Chat(_)
        // Words for the person's own agents, on their machine.
        | C::Agents {}
        | C::MailPut { .. }
        | C::MailState { .. }
        | C::MailList { .. }
        | C::MailRead { .. }
        | C::MailQuiet { .. }
        | C::MailStop { .. }
        | C::MailCrewSees { .. }
        | C::MyWork { .. }
        | C::PtyOpen { .. }
        | C::PtyRead { .. }
        | C::PtyResumeWith { .. }
        | C::PtyReturn { .. }
        | C::PtyResume { .. }
        | C::PtyClear { .. }
        | C::Exec { .. }
        | C::FsList { .. }
        | C::FsRead { .. }
        | C::FsWrite { .. }
        | C::FsStat { .. }
        | C::FsMkdir { .. }
        | C::FsRename { .. }
        | C::FsRemove { .. }
        | C::FsWatch { .. }
        | C::FsUnwatch { .. }
        | C::AtlasUpdate {}
        | C::Upgrade { .. }
        | C::UpgradeAnnounce { .. }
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
        | C::AgentBind { .. }
        | C::AgentPaneExited { .. }
        | C::AgentSend { .. }
        | C::AgentInterrupt { .. }
        | C::AgentLaunch { .. }
        | C::WorktreeCreate { .. }
        | C::WorktreeRemove { .. }
        | C::ProjectService { .. }
        | C::ProjectAction { .. }
        | C::GitStage { .. }
        | C::GitUnstage { .. }
        | C::GitCommit { .. }
        | C::GitCommitMessage { .. }
        | C::GitPush { .. }
        | C::GitPrCreate { .. }
        | C::CrewServers {}
        | C::CrewHostStart {}
        | C::CrewCall { .. }
        | C::Computer(_)
        | C::Folder(_)
        | C::Channel(_)
        // It says every chat's folder and session.
        | C::RunningList {} => Ability::Computer,
    }
}

/// What a card needs of whoever answers it, on top of [`Ability::Answer`]: the card of a secret is `Secrets`, of a budget `Budgets`,
/// one a guard or a rail raised `Rails` when the answer overrides it, one that would change what the crew may do `Policy`.
/// Anything a person only decides about the task is `Answer`.
pub fn card_ability(action: Option<&TaskAction>, value: &str) -> Ability {
    use TaskAction as A;
    match action {
        Some(A::ProvideSecret { .. }) => Ability::Secrets,
        Some(A::Budget { .. }) => Ability::Budgets,
        Some(A::Refused { .. } | A::ProveUi { .. })
            if value == crate::crew::runner::REFUSAL_OVERRIDE =>
        {
            Ability::Rails
        }
        Some(A::AddTrigger { .. } | A::UnattendedEngine { .. }) => Ability::Policy,
        Some(A::ConnectGithub { .. } | A::SignInEngine { .. }) => Ability::Settings,
        _ => Ability::Answer,
    }
}

/// `roles` of `member_list`: for every role what it can and cannot do, from [`Ability::min_role`], so a screen that words
/// them cannot disagree with what hostd enforces.
pub fn roles_view() -> Value {
    let names = |role: Role, can: bool| -> Vec<&'static str> {
        Ability::ALL
            .into_iter()
            .filter(|a| (a.min_role() <= role) == can)
            .map(Ability::name)
            .collect()
    };
    Role::ALL
        .into_iter()
        .map(|r| json!({"role": r.name(), "can": names(r, true), "cannot": names(r, false)}))
        .collect()
}

/// `abilities` of `member_list`: every ability with the least role that has it.
pub fn abilities_view() -> Value {
    Ability::ALL
        .into_iter()
        .map(|a| json!({"id": a.name(), "min_role": a.min_role().name()}))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(v: Value) -> HostCmd {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_role_may_do_what_the_roles_below_it_may() {
        assert!(Role::Viewer < Role::Operator && Role::Operator < Role::Owner);
        let view = roles_view();
        let viewer = view
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["role"] == "viewer")
            .unwrap();
        assert_eq!(viewer["can"], json!(["see"]));
        let operator = view
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["role"] == "operator")
            .unwrap();
        assert_eq!(operator["can"], json!(["see", "task", "answer", "mode"]));
        // It says every chat's folder and session, which nobody who only looks at a crew is shown.
        assert_eq!(
            ability_of(&cmd(json!({"cmd": "running_list", "args": {}}))),
            Ability::Computer
        );
        assert!(
            operator["cannot"]
                .as_array()
                .unwrap()
                .contains(&json!("secrets"))
        );
    }

    /// A command of wire name `name` with the fewest arguments that parse: each field serde reports missing gets the first sample
    /// it accepts (the way `protocol_golden` reads the real deserializer).
    fn probe(name: &str) -> HostCmd {
        let samples = [
            json!(""),
            json!(false),
            json!(0),
            json!({"do": "resume"}),
            json!([]),
            json!({}),
        ];
        // The reader hostd uses: the chat's commands are an enum of their own.
        let read = |args: &serde_json::Map<String, Value>| {
            let line = json!({"id": 1, "cmd": name, "args": args}).to_string();
            crate::protocol::Request::from_line(&line)
        };
        let mut args = serde_json::Map::new();
        loop {
            let err = match read(&args) {
                Ok(r) => return r.cmd,
                Err(e) => e.to_string(),
            };
            let field = err
                .strip_prefix("missing field `")
                .and_then(|r| r.split('`').next())
                .unwrap_or_else(|| panic!("{name}: {err}"))
                .to_string();
            let fits = samples.iter().find(|s| {
                let mut with = args.clone();
                with.insert(field.clone(), (*s).clone());
                read(&with)
                    .err()
                    .is_none_or(|e| !e.to_string().contains("invalid type"))
            });
            assert!(!args.contains_key(&field), "{name}: {err}");
            args.insert(field, fits.cloned().unwrap_or(Value::Null));
        }
    }

    const TABLE_START: &str = "<!-- role-table:start -->";
    const TABLE_END: &str = "<!-- role-table:end -->";

    /// The table of the design note, as hostd enforces it: every command of `testdata/hostd/commands.json` under the ability it
    /// needs with its arguments empty (a mode that runs without asking, in a command that takes one, needs more: the note says so).
    fn rendered_table() -> String {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let wire: Value = serde_json::from_str(
            &std::fs::read_to_string(root.join("../../testdata/hostd/commands.json")).unwrap(),
        )
        .unwrap();
        let mut by: std::collections::BTreeMap<&'static str, Vec<String>> = Default::default();
        for name in wire["commands"].as_object().unwrap().keys() {
            by.entry(ability_of(&probe(name)).name())
                .or_default()
                .push(format!("`{name}`"));
        }
        let mut out = String::from("| Ability | Least role | Commands |\n|---|---|---|\n");
        for a in Ability::ALL {
            let cmds = by.remove(a.name()).unwrap_or_default().join(", ");
            // `rails` and `bypass` are reached by what a command carries (a mode) or what it answers (a call held by a rail).
            let cmds = if cmds.is_empty() {
                "none by name: see below".to_string()
            } else {
                cmds
            };
            out += &format!("| `{}` | {} | {cmds} |\n", a.name(), a.min_role().name());
        }
        out
    }

    // The note's table is the table hostd enforces: it is written from `ability_of`, never by hand (`UPDATE_FIXTURES=1` rewrites it).
    #[test]
    fn the_design_note_lists_every_command_under_the_ability_hostd_enforces() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/architecture/crew-autonomous-organizations/crew-members.md");
        let doc = std::fs::read_to_string(&path).unwrap();
        let (from, to) = (
            doc.find(TABLE_START).expect("start marker") + TABLE_START.len(),
            doc.find(TABLE_END).expect("end marker"),
        );
        let fresh = format!("\n{}", rendered_table());
        if std::env::var_os("UPDATE_FIXTURES").is_some() && doc[from..to] != fresh {
            std::fs::write(&path, format!("{}{fresh}{}", &doc[..from], &doc[to..])).unwrap();
            return;
        }
        assert_eq!(
            &doc[from..to],
            fresh,
            "the role table of crew-members.md is stale: UPDATE_FIXTURES=1 cargo test -p atlas-host the_design_note"
        );
    }

    #[test]
    fn a_mode_that_runs_without_asking_needs_the_owner_and_asking_does_not() {
        let set = |mode: &str| {
            ability_of(&cmd(
                json!({"cmd": "crewmate_set_approval", "args": {"id": "c", "mode": mode}}),
            ))
        };
        assert_eq!(set("ask"), Ability::Mode);
        assert_eq!(set("edits"), Ability::Mode);
        assert_eq!(set("bypass"), Ability::Bypass);
        assert_eq!(set("auto"), Ability::Bypass);
        assert_eq!(set("full"), Ability::Bypass);
        let settings =
            |args: Value| ability_of(&cmd(json!({"cmd": "crew_settings_set", "args": args})));
        assert_eq!(settings(json!({"allow_bypass": true})), Ability::Bypass);
        assert_eq!(settings(json!({"allow_bypass": false})), Ability::Settings);
        assert_eq!(
            settings(json!({"default_approval": "bypass"})),
            Ability::Bypass
        );
    }

    #[test]
    fn a_card_that_gives_something_away_needs_more_than_answering() {
        let secret = TaskAction::ProvideSecret {
            name: "K".into(),
            label: "l".into(),
            reason: "r".into(),
        };
        assert_eq!(card_ability(Some(&secret), "value"), Ability::Secrets);
        let refused = TaskAction::Refused { reasons: vec![] };
        assert_eq!(card_ability(Some(&refused), "override"), Ability::Rails);
        assert_eq!(card_ability(Some(&refused), "retry"), Ability::Answer);
        let choose = TaskAction::Choose {
            question: "q".into(),
            options: vec![],
        };
        assert_eq!(card_ability(Some(&choose), "a"), Ability::Answer);
    }
}
