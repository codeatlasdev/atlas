//! Who may call which hook route (issue #200).
//!
//! The hook server has one global token: it opens every route, and it sits in a file only the crew user
//! reads. A crewmate that runs as its own Linux user cannot read that file and must not hold that token:
//! with it any crewmate could answer another's approvals or ask as another. So an isolated crewmate
//! carries a token of its own ([`crate::crew::store::CrewStore::ensure_hook_token`]) that opens only its
//! own routes, and this module is where that is decided. Pure: no sockets, so every refusal is a test.

use serde_json::Value;

use crate::crew::pane;
use crate::crew::spawn::protocol::TaskRef;

/// The crew routes (`POST /crew/<id>/<route>`) an agent's MCP server calls with its own token: the one
/// list, read by [`authorize`]; `hook_server::route_crew` dispatches the same names (a test over a real
/// socket keeps the two in step). The webhook route is not here: it is for outsiders.
pub(crate) const AGENT_ROUTES: &[&str] = &[
    "ask",
    "set_profile",
    "capture",
    "locate",
    "ui_gate",
    "set_ui",
    // Delegation through hostd (`crew::delegation`): the MCP tools `delegate`, `task_status` and `my_tasks`.
    "delegate",
    "task_status",
    "my_tasks",
    // The other agents of the project, and a message to one (`mail::crewmates`).
    "atlas_agents",
    "atlas_agent_send",
    // The channels the crewmate is a member of (`crate::channels`).
    "atlas_channels",
    "atlas_channel_read",
    "atlas_channel_send",
    "atlas_channel_create",
    "atlas_channel_leave",
    // What the task may use (`crew::resources`, #710).
    "my_limits",
    // Organization memory (`crew::knowledge`): the MCP tools `knowledge_add`, `knowledge_search`, `knowledge_retract`.
    "knowledge_add",
    "knowledge_search",
    "knowledge_retract",
    // The project tools and the gate of the task's own work tree (`crew::devenv`): `atlas_start_service`..., `gate` and
    // `gate_status` (a run that outlives the tool-call wait is polled with it).
    "dev",
    "gate",
    "gate_status",
    // The git credential helper of the agent (`atlas crew git-credential`), not its MCP server.
    "git_credential",
    // What the crewmate may use (`crew::capability`): `tools/list` and the `my_capabilities` tool read it.
    "capabilities",
    // A secret, as a lease for one operation (`crew::secrets`): `atlas crew secret get` and `exec`.
    "secret",
    // The names of the secrets the task may use (never a value): the `secrets` tool.
    "secrets",
    // The `docker` shim of a crewmate that has no containers: tells the owner (`crew::containers::needed`).
    "containers_needed",
    // The engine's gate reports in for a turn (`atlas crew gate`, opencode's plugin): R16.
    "gate_ready",
];

/// Who the presented token says is calling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Caller {
    /// The global token: hostd's own tools, the desktop's agents, `atlas hook` of a terminal.
    Global,
    /// A crewmate's own token: this crewmate and nothing else.
    Crewmate(String),
    /// The token of one running task of a crewmate that is not its own Linux user (`crew::task_hooks`, #1091): that
    /// crewmate's routes, for that task's pane only, until the task ends.
    Task { crewmate: String, task: String },
}

/// What to do with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allow,
    /// Authenticated, but not for this route or this crewmate.
    Forbidden,
}

/// A connection that came in on a crewmate's gateway address (`crew::gateway`, `via`) is that crewmate's: only its own token
/// is for it. A token stolen from crewmate B, or hostd's global one, does not work from A's namespace (the address says
/// which namespace the connection is from). `own_gateway` is the gateway of the crewmate the token belongs to. A loopback
/// connection (`via` is `None`) is the server's own and unchanged.
pub(crate) fn via_gateway_ok(
    via: Option<std::net::Ipv4Addr>,
    caller: &Caller,
    own_gateway: Option<std::net::Ipv4Addr>,
) -> bool {
    match (via, caller) {
        (None, _) => true,
        (Some(gw), Caller::Crewmate(_)) => own_gateway == Some(gw),
        // A task token is for a crewmate with no namespace: it has no gateway to come in on.
        (Some(_), Caller::Global | Caller::Task { .. }) => false,
    }
}

/// Whether a request speaks as a crewmate: one of its routes, or an event of its pane. On a person's own computer
/// hostd's global token, which every process of the account can read, may not (`docs/crew.md`).
pub(crate) fn speaks_as_a_crewmate(path: &str, body: &Value) -> bool {
    if let Some(rest) = path.strip_prefix("/crew/") {
        return rest
            .split_once('/')
            .is_some_and(|(_, sub)| AGENT_ROUTES.contains(&sub));
    }
    path.starts_with("/hook/")
        && body["pane_key"]
            .as_str()
            .is_some_and(pane::is_crewmate_pane)
}

/// Decide whether `caller` may `POST path` with `body` (the parsed JSON, `Null` for a body that is not
/// JSON, as on `/crew/…` routes).
pub(crate) fn authorize(caller: &Caller, path: &str, body: &Value) -> Verdict {
    let id = match caller {
        Caller::Global => return Verdict::Allow,
        Caller::Crewmate(id) => id.as_str(),
        Caller::Task { crewmate, task } => {
            // The pane key is text the caller writes: a task's token never speaks for another task's pane.
            match claim_of(crewmate, body) {
                Claim::None => {}
                Claim::Task(t) if t == task => {}
                _ => return Verdict::Forbidden,
            }
            crewmate.as_str()
        }
    };
    if let Some(rest) = path.strip_prefix("/crew/") {
        // `/crew/<id>/ask`, `/crew/<id>/set_profile`: its own id only. The webhook route
        // (`/crew/<id>/hook/<token>`) is for outsiders holding the webhook's own token and never for an
        // agent: refused here whatever the id.
        let Some((target, sub)) = rest.split_once('/') else {
            return Verdict::Forbidden;
        };
        return verdict(target == id && AGENT_ROUTES.contains(&sub));
    }
    let Some(rest) = path.strip_prefix("/hook/") else {
        return Verdict::Forbidden;
    };
    // `/hook/<agent>` or `/hook/<agent>/decision`, for a pane of this crewmate. An event with no pane key
    // cannot be attributed, so it is not this crewmate's to send.
    let agent_ok = {
        let agent = rest.strip_suffix("/decision").unwrap_or(rest);
        !agent.is_empty() && !agent.contains('/')
    };
    let pane_ok = body["pane_key"]
        .as_str()
        .is_some_and(|p| pane::is_pane_of(p, id));
    verdict(agent_ok && pane_ok)
}

/// Which task a request says it is (#951): the task part of the pane key it carries. Text the caller chose, so a
/// claim is only ever compared with what the kernel says ([`bind`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Claim<'a> {
    /// The request carries no pane (`set_profile`, `my_tasks`): it only needs to come from a live task.
    None,
    Task(&'a str),
    /// A pane key that is not of this crewmate's or whose task part is not one plain name.
    Malformed,
}

/// The claim of a hook request of crewmate `id`. An empty or absent pane is no claim.
pub(crate) fn claim_of<'a>(id: &str, body: &'a Value) -> Claim<'a> {
    match &body["pane_key"] {
        Value::Null => Claim::None,
        Value::String(p) if p.is_empty() => Claim::None,
        Value::String(p) => pane::task_id(p, id).map_or(Claim::Malformed, Claim::Task),
        _ => Claim::Malformed,
    }
}

/// Why a request from an isolated crewmate's token was refused by the binding. `code` is what the audit records.
/// The binding only runs where there is a spawn helper (Unix); the rules compile everywhere and are tested everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) enum Refusal {
    /// The helper found no such connection (it was closed, or it is in no live task's network view).
    NoConnection,
    /// Processes hold the socket, none descends from a live task's agent: what an ended task left behind.
    NoLiveTask,
    /// The socket is held by processes of two tasks (it was passed between them): it is nobody's.
    SeveralTasks,
    /// The caller is another crewmate's process.
    OtherCrewmate,
    /// The caller is a live task, not the one its pane key names: a sibling.
    OtherTask,
    /// The pane key is not of this crewmate's or names no plain task.
    MalformedClaim,
}

impl Refusal {
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::NoConnection => "no_connection",
            Self::NoLiveTask => "no_live_task",
            Self::SeveralTasks => "several_tasks",
            Self::OtherCrewmate => "other_crewmate",
            Self::OtherTask => "other_task",
            Self::MalformedClaim => "malformed_claim",
        }
    }
}

/// May a request that claims `claim` be served, given what the spawn helper found on its connection: `holders`
/// processes hold the socket and `tasks` are the live tasks they descend from. `user` is the crewmate's Linux user.
/// Pure, so every refusal is a test without a socket.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn bind(
    user: &str,
    claim: Claim<'_>,
    holders: usize,
    tasks: &[TaskRef],
) -> Result<(), Refusal> {
    if claim == Claim::Malformed {
        return Err(Refusal::MalformedClaim);
    }
    let task = match tasks {
        [] if holders == 0 => return Err(Refusal::NoConnection),
        [] => return Err(Refusal::NoLiveTask),
        [one] => one,
        _ => return Err(Refusal::SeveralTasks),
    };
    if task.user != user {
        return Err(Refusal::OtherCrewmate);
    }
    match claim {
        Claim::Task(t) if t != task.task => Err(Refusal::OtherTask),
        _ => Ok(()),
    }
}

/// What a caller's hook event may carry into hostd. A crewmate's own token (an isolated crewmate) comes from a
/// process that controls everything it says, and `session_file` is a path hostd opens as the crew user to name the
/// chat and to serve its history (`agents::history`, `agents::tree`): a crewmate could name another crewmate's
/// files or `hostd.token`. The session files of such a crewmate live in its own home, which hostd cannot read
/// anyway, so the path is dropped, not checked. So are the folders `agents::place` opens to say where an agent works.
/// The global token (hostd's own agents, the desktop's) keeps them.
pub(crate) fn scrub(caller: &Caller, body: &mut Value) {
    if !matches!(caller, Caller::Global)
        && let Some(p) = body.get_mut("payload").and_then(Value::as_object_mut)
    {
        for path in ["session_file", "cwd", "work_path", "shell_path"] {
            p.remove(path);
        }
    }
}

fn verdict(ok: bool) -> Verdict {
    if ok {
        Verdict::Allow
    } else {
        Verdict::Forbidden
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_connection_on_a_crewmates_gateway_takes_only_that_crewmates_token() {
        use std::net::Ipv4Addr;
        let (a, b) = (Ipv4Addr::new(198, 18, 0, 1), Ipv4Addr::new(198, 18, 0, 5));
        let me = Caller::Crewmate("a".into());
        // On loopback nothing changes: any caller.
        assert!(via_gateway_ok(None, &Caller::Global, None));
        assert!(via_gateway_ok(None, &me, Some(a)));
        // On A's gateway: A's own token only.
        assert!(via_gateway_ok(Some(a), &me, Some(a)));
        assert!(
            !via_gateway_ok(Some(b), &me, Some(a)),
            "A's token on B's gateway"
        );
        assert!(
            !via_gateway_ok(Some(a), &Caller::Crewmate("b".into()), Some(b)),
            "B's token on A's gateway"
        );
        assert!(
            !via_gateway_ok(Some(a), &me, None),
            "a crewmate with no gateway has none to come in on"
        );
        assert!(
            !via_gateway_ok(Some(a), &Caller::Global, None),
            "hostd's global token never comes from a namespace"
        );
    }

    use super::*;
    use serde_json::json;

    const A: &str = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
    const B: &str = "4f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";

    fn me() -> Caller {
        Caller::Crewmate(A.into())
    }

    #[test]
    fn the_global_token_opens_everything_as_before() {
        for path in [
            "/hook/claude",
            "/hook/omp/decision",
            "/crew/x/ask",
            "/crew/x/hook/tok",
            "/nope",
        ] {
            assert_eq!(
                authorize(&Caller::Global, path, &Value::Null),
                Verdict::Allow,
                "{path}"
            );
        }
    }

    // Regression (merging #200 with the crew tools of #211, #213, #215, #216 and #367): the crew routes an
    // agent's MCP server posts to are one list, `AGENT_ROUTES`. #223 listed only `ask` and `set_profile`,
    // so with its own token an isolated crewmate got a 403 from `capture`, `locate`, `ui_gate` and
    // `set_ui`: no UI task could ever prove itself.
    #[test]
    fn a_crewmate_may_call_every_agent_route_only_as_itself() {
        // The names the agent's tools post to (`crew/mcp.rs`, the git credential helper): written out, so
        // shrinking the constant fails here.
        let mut routes = AGENT_ROUTES.to_vec();
        routes.sort_unstable();
        assert_eq!(
            routes,
            [
                "ask",
                "atlas_agent_send",
                "atlas_agents",
                "atlas_channel_create",
                "atlas_channel_leave",
                "atlas_channel_read",
                "atlas_channel_send",
                "atlas_channels",
                "capabilities",
                "capture",
                "containers_needed",
                "delegate",
                "dev",
                "gate",
                "gate_ready",
                "gate_status",
                "git_credential",
                "knowledge_add",
                "knowledge_retract",
                "knowledge_search",
                "locate",
                "my_limits",
                "my_tasks",
                "secret",
                "secrets",
                "set_profile",
                "set_ui",
                "task_status",
                "ui_gate"
            ]
        );
        for sub in AGENT_ROUTES {
            assert_eq!(
                authorize(&me(), &format!("/crew/{A}/{sub}"), &Value::Null),
                Verdict::Allow,
                "{sub}"
            );
            assert_eq!(
                authorize(&me(), &format!("/crew/{B}/{sub}"), &Value::Null),
                Verdict::Forbidden,
                "{sub} as another"
            );
        }
        // A route that is not an agent's (and does not exist) stays closed.
        for sub in ["hook", "delete", "capture2", "Capture", ""] {
            assert_eq!(
                authorize(&me(), &format!("/crew/{A}/{sub}"), &Value::Null),
                Verdict::Forbidden,
                "{sub:?}"
            );
        }
    }

    // `atlas_agents` and `atlas_agent_send` speak for who the token says: the crewmate of the path, and the task of the
    // pane, which a task's token cannot name for another. What the body says in `args` is only to whom and what.
    #[test]
    fn the_agents_routes_take_the_caller_from_the_token_never_from_the_body() {
        let task = Caller::Task {
            crewmate: A.into(),
            task: "t1".into(),
        };
        for sub in ["atlas_agents", "atlas_agent_send", "atlas_channel_send"] {
            let own = format!("/crew/{A}/{sub}");
            let other = format!("/crew/{B}/{sub}");
            let body = |pane: String| json!({"pane_key": pane, "args": {"crewmate": B, "from": B}});
            let mine = body(format!("crew:{A}:t1"));
            assert_eq!(authorize(&task, &own, &mine), Verdict::Allow, "{sub}");
            assert_eq!(authorize(&task, &other, &mine), Verdict::Forbidden, "{sub}");
            for pane in [format!("crew:{A}:t2"), format!("crew:{B}:t1")] {
                assert_eq!(
                    authorize(&task, &own, &body(pane.clone())),
                    Verdict::Forbidden,
                    "{sub} for {pane}"
                );
            }
            assert_eq!(authorize(&me(), &other, &mine), Verdict::Forbidden, "{sub}");
        }
    }

    #[test]
    fn a_crewmate_may_ask_and_set_its_profile_only_as_itself() {
        for sub in ["ask", "set_profile"] {
            assert_eq!(
                authorize(&me(), &format!("/crew/{A}/{sub}"), &Value::Null),
                Verdict::Allow
            );
            // The incident this module exists for: asking, or renaming, as another crewmate.
            assert_eq!(
                authorize(&me(), &format!("/crew/{B}/{sub}"), &Value::Null),
                Verdict::Forbidden,
                "{sub} as another"
            );
        }
    }

    // An agent holding its own token must not be able to fire a webhook trigger (those are for outsiders
    // with the webhook's token), nor probe routes that do not exist.
    #[test]
    fn a_crewmate_cannot_use_the_webhook_route_or_anything_unlisted() {
        for path in [
            format!("/crew/{A}/hook/sometoken"),
            format!("/crew/{A}"),
            format!("/crew/{A}/"),
            format!("/crew/{A}/ask/extra"),
            "/crew/".to_string(),
            "/bots/x/hook/t".to_string(),
            "/".to_string(),
            "/other".to_string(),
            format!("/crew/{A}x/ask"),
            format!("/crew/{}/ask", &A[..35]),
        ] {
            assert_eq!(
                authorize(&me(), &path, &json!({})),
                Verdict::Forbidden,
                "{path}"
            );
        }
    }

    #[test]
    fn agent_hooks_and_decisions_are_allowed_only_for_the_crewmates_own_panes() {
        let own = json!({"pane_key": format!("crew:{A}:t1"), "payload": {}});
        let other = json!({"pane_key": format!("crew:{B}:t1"), "payload": {}});
        for path in ["/hook/claude", "/hook/omp", "/hook/codex/decision"] {
            assert_eq!(authorize(&me(), path, &own), Verdict::Allow, "{path}");
            assert_eq!(
                authorize(&me(), path, &other),
                Verdict::Forbidden,
                "{path}: another's pane"
            );
        }
        // A terminal pane of the person's own desktop is not a crewmate's.
        for pane in [
            json!("p1"),
            json!(""),
            json!(null),
            json!(7),
            json!(format!("crew:{A}x:t")),
        ] {
            assert_eq!(
                authorize(&me(), "/hook/claude", &json!({"pane_key": pane})),
                Verdict::Forbidden,
                "{pane}"
            );
        }
        // No pane key at all: unattributable, so not allowed.
        assert_eq!(
            authorize(&me(), "/hook/claude", &json!({})),
            Verdict::Forbidden
        );
        assert_eq!(
            authorize(&me(), "/hook/claude", &Value::Null),
            Verdict::Forbidden
        );
    }

    #[test]
    fn malformed_hook_paths_are_forbidden_even_with_an_own_pane() {
        let own = json!({"pane_key": format!("crew:{A}:t1")});
        for path in [
            "/hook/",
            "/hook//decision",
            "/hook/a/b",
            "/hook/a/b/decision",
            "/hook",
        ] {
            assert_eq!(authorize(&me(), path, &own), Verdict::Forbidden, "{path}");
        }
    }

    // Security review 5 (the class): a crewmate's hook event named `session_file: <another crewmate's file>` and
    // hostd, as the crew user, read it for the chat title and the history the phone shows.
    #[test]
    fn a_crewmates_event_cannot_name_a_session_file_for_hostd_to_open() {
        let ev = || json!({"pane_key": "p", "payload": {"event": "agent_start", "session_file": "/var/lib/atlas-cm/x/work/.env", "model": "m"}});
        let mut mine = ev();
        scrub(&me(), &mut mine);
        assert!(mine["payload"].get("session_file").is_none(), "{mine}");
        assert_eq!(
            mine["payload"]["model"], "m",
            "the rest of the event is kept"
        );
        let mut global = ev();
        scrub(&Caller::Global, &mut global);
        assert_eq!(
            global["payload"]["session_file"],
            "/var/lib/atlas-cm/x/work/.env"
        );
        let mut none = json!({"pane_key": "p"});
        scrub(&me(), &mut none);
        assert_eq!(none, json!({"pane_key": "p"}));
    }

    // #1439 opens the folder an event names to say which checkout and branch the agent works in. A crewmate would pick
    // that folder: a `.git` of its own that links anywhere, or a FIFO that never answers.
    #[test]
    fn a_crewmates_event_cannot_name_a_folder_for_hostd_to_open() {
        let t = tempfile::tempdir().unwrap();
        let at = t.path().join("shop");
        std::fs::create_dir_all(at.join(".git")).unwrap();
        let (dir, file) = (at.to_string_lossy(), at.join("a.rs"));
        for payload in [
            json!({"event": "session_start", "cwd": dir}),
            json!({"event": "pre_tool_use", "work_path": file, "cwd": dir}),
            json!({"event": "tool_call", "tool_name": "write", "tool_input": {"path": file}, "cwd": dir}),
            json!({"event": "tool_call", "tool_name": "write", "tool_input": {"path": file}}),
        ] {
            let place = |caller: &Caller| {
                let mut body = json!({"pane_key": "p", "payload": payload.clone()});
                scrub(caller, &mut body);
                let hub = crate::agents::AgentHub::default();
                hub.apply("omp", &body).unwrap().1.work_dir
            };
            assert_eq!(place(&me()), None, "{payload}");
            if payload.get("cwd").is_some() {
                assert_eq!(place(&Caller::Global).as_deref(), Some(&*dir), "{payload}");
            }
        }
    }

    // ---- #951: a request is the task that makes it ----

    const USER: &str = "atlas-cm-3f2a9c1e5b7d";

    fn task(user: &str, t: &str) -> TaskRef {
        TaskRef {
            user: user.into(),
            task: t.into(),
        }
    }

    #[test]
    fn a_claim_is_the_task_of_the_pane_key_and_nothing_else() {
        let pane = |p: Value| json!({ "pane_key": p });
        assert_eq!(
            claim_of(A, &pane(json!(format!("crew:{A}:t1")))),
            Claim::Task("t1")
        );
        // No pane, an empty one: no claim (`set_profile`, `my_tasks`).
        assert_eq!(claim_of(A, &json!({})), Claim::None);
        assert_eq!(claim_of(A, &pane(json!(null))), Claim::None);
        assert_eq!(claim_of(A, &pane(json!(""))), Claim::None);
        assert_eq!(claim_of(A, &Value::Null), Claim::None);
        // A pane that is not of this crewmate, has no task, a task that is not one plain name, or is not text.
        for bad in [
            json!(format!("crew:{B}:t1")),
            json!(format!("crew:{A}")),
            json!(format!("crew:{A}:")),
            json!(format!("crew:{A}:../x")),
            json!(format!("crew:{A}:a/b")),
            json!("p1"),
            json!(7),
            json!(["crew"]),
        ] {
            assert_eq!(claim_of(A, &pane(bad.clone())), Claim::Malformed, "{bad}");
        }
    }

    // Every row of the design table (docs/architecture/crew-autonomous-organizations/hook-task-binding.md).
    #[test]
    fn a_request_is_served_only_as_the_one_live_task_that_holds_its_connection() {
        let one = [task(USER, "t1")];
        // The task is the one the pane names, or the request names none.
        assert_eq!(bind(USER, Claim::Task("t1"), 1, &one), Ok(()));
        assert_eq!(bind(USER, Claim::None, 3, &one), Ok(()));
        // Sibling impersonation: a live task naming another.
        assert_eq!(
            bind(USER, Claim::Task("t2"), 1, &one),
            Err(Refusal::OtherTask)
        );
        // An ended task's leftover: processes hold the socket, none is a live task's.
        assert_eq!(
            bind(USER, Claim::Task("t1"), 2, &[]),
            Err(Refusal::NoLiveTask)
        );
        assert_eq!(bind(USER, Claim::None, 1, &[]), Err(Refusal::NoLiveTask));
        // Not found at all.
        assert_eq!(
            bind(USER, Claim::Task("t1"), 0, &[]),
            Err(Refusal::NoConnection)
        );
        // A socket held across two tasks is nobody's.
        let two = [task(USER, "t1"), task(USER, "t2")];
        assert_eq!(
            bind(USER, Claim::Task("t1"), 2, &two),
            Err(Refusal::SeveralTasks)
        );
        // Another crewmate's process.
        assert_eq!(
            bind(
                USER,
                Claim::Task("t1"),
                1,
                &[task("atlas-cm-4f2a9c1e5b7d", "t1")]
            ),
            Err(Refusal::OtherCrewmate)
        );
        // A pane that names nothing usable is refused before anything else.
        assert_eq!(
            bind(USER, Claim::Malformed, 1, &one),
            Err(Refusal::MalformedClaim)
        );
    }

    // #1091: a task's own token opens its crewmate's agent routes for that task's pane only.
    #[test]
    fn a_task_token_opens_the_agent_routes_for_its_own_pane_only() {
        let me = Caller::Task {
            crewmate: A.into(),
            task: "t1".into(),
        };
        let own = json!({"pane_key": format!("crew:{A}:t1")});
        let sibling = json!({"pane_key": format!("crew:{A}:t2")});
        let other_crewmate = json!({"pane_key": format!("crew:{B}:t1")});
        for route in AGENT_ROUTES {
            let path = format!("/crew/{A}/{route}");
            assert_eq!(authorize(&me, &path, &own), Verdict::Allow, "{route}");
            assert_eq!(
                authorize(&me, &path, &json!({})),
                Verdict::Allow,
                "{route} with no pane"
            );
            assert_eq!(
                authorize(&me, &path, &sibling),
                Verdict::Forbidden,
                "{route} as a sibling"
            );
            assert_eq!(authorize(&me, &path, &other_crewmate), Verdict::Forbidden);
            assert_eq!(
                authorize(&me, &format!("/crew/{B}/{route}"), &own),
                Verdict::Forbidden,
                "{route} of another crewmate"
            );
        }
        assert_eq!(authorize(&me, "/hook/claude", &own), Verdict::Allow);
        assert_eq!(authorize(&me, "/hook/omp/decision", &own), Verdict::Allow);
        assert_eq!(authorize(&me, "/hook/claude", &sibling), Verdict::Forbidden);
        assert_eq!(
            authorize(&me, "/hook/claude", &json!({})),
            Verdict::Forbidden
        );
        assert_eq!(
            authorize(&me, &format!("/crew/{A}/hook/tok"), &own),
            Verdict::Forbidden,
            "the webhook route is never an agent's"
        );
        // A task token never comes in on a gateway, and its events lose `session_file` as a crewmate's do.
        assert!(!via_gateway_ok(
            Some(std::net::Ipv4Addr::new(198, 18, 0, 1)),
            &me,
            None
        ));
        let mut body = json!({"payload": {"session_file": "/x", "k": 1}});
        scrub(&me, &mut body);
        assert_eq!(body, json!({"payload": {"k": 1}}));
    }

    #[test]
    fn every_refusal_has_its_own_code_for_the_audit() {
        let all = [
            Refusal::NoConnection,
            Refusal::NoLiveTask,
            Refusal::SeveralTasks,
            Refusal::OtherCrewmate,
            Refusal::OtherTask,
            Refusal::MalformedClaim,
        ];
        let codes: std::collections::HashSet<_> = all.iter().map(|r| r.code()).collect();
        assert_eq!(codes.len(), all.len());
    }
}
