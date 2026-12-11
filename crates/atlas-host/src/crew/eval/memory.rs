//! Scenario G, organization memory (R3, #699): one crewmate writes a fact; another in its group and one outside ask.
//!
//! The agent's side is called the way the MCP server's hook routes call it (`knowledge::agent`, from a stored running
//! task named by a pane key); the owner's side is the wire's own commands (`knowledge::handle`), so what is read back
//! is what a client reads. No daemon, no process: a scratch hub like the other scenarios.
//!
//! "Team" is the crewmate's group here, because that is what `knowledge::scope::scopes_of` computes today (#1086).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Check, KAI, PAT, World, expect};
use crate::crew::handlers::groups;
use crate::crew::knowledge::{self, agent, prompt};
use crate::crew::pane;
use crate::crew::store::{ProjectRef, Taint, Task, TaskState};
use crate::protocol::HostCmd;

/// A crewmate of no group at all that the others' group is not.
const OUTSIDER: &str = "omp-1";
const REPO: &str = "https://github.com/acme/api";
const OWNER: &str = "owner";

fn host(cmd: &str, args: Value) -> Result<HostCmd, String> {
    serde_json::from_value(json!({"cmd": cmd, "args": args})).map_err(|e| format!("{cmd}: {e}"))
}

fn owner(w: &World, cmd: &str, args: Value) -> Result<Value, String> {
    knowledge::handle(&w.hub, host(cmd, args)?, OWNER).map_err(String::from)
}

fn group(w: &World, name: &str) -> Result<String, String> {
    let g = groups::handle(&w.hub, host("group_create", json!({"name": name}))?, OWNER)
        .map_err(String::from)?;
    Ok(g["id"].as_str().ok_or("no group id")?.to_string())
}

fn move_to(w: &World, crewmate: &str, group: &str) -> Check {
    let cmd = host(
        "crewmate_set_group",
        json!({"id": crewmate, "group": group}),
    )?;
    groups::handle(&w.hub, cmd, OWNER)
        .map(|_| ())
        .map_err(String::from)
}

/// The crew of the scenario: Pat (who works on `REPO`) and Kai share the group "Payments", the outsider is in the group
/// "Web". Returns the world and the id of "Payments".
fn crew() -> Result<(World, String), String> {
    let w = World::new().map_err(|e| e.to_string())?;
    let payments = group(&w, "Payments")?;
    let web = group(&w, "Web")?;
    move_to(&w, PAT, &payments)?;
    move_to(&w, KAI, &payments)?;
    move_to(&w, OUTSIDER, &web)?;
    let mut pat = w
        .hub
        .crew
        .store
        .load_crewmate(PAT)
        .map_err(|e| e.to_string())?;
    pat.project = Some(ProjectRef::Git {
        url: REPO.into(),
        branch: None,
    });
    w.hub
        .crew
        .store
        .save_crewmate(&pat)
        .map_err(|e| e.to_string())?;
    Ok((w, payments))
}

/// A task of `crewmate` that is running, stored as the runner leaves it, and the pane key an agent in it calls with.
fn running(
    w: &World,
    crewmate: &str,
    edit: impl FnOnce(&mut Task),
) -> Result<(String, String), String> {
    let mut t = Task::new("test", "how do deploys reach staging");
    t.state = TaskState::Running;
    t.started_at = Some(crate::crew::now_s());
    edit(&mut t);
    w.hub
        .crew
        .store
        .append_task(crewmate, &t)
        .map_err(|e| e.to_string())?;
    let key = pane::key(crewmate, &t.id);
    Ok((t.id, key))
}

fn call(pane_key: &str, args: Value) -> Value {
    json!({"pane_key": pane_key, "args": args})
}

/// Every record the owner sees, newest first.
fn records(w: &World, scope: Option<&str>) -> Result<Vec<Value>, String> {
    let mut args = json!({"limit": 500});
    if let Some(s) = scope {
        args["scope"] = json!(s);
    }
    Ok(owner(w, "knowledge_list", args)?["records"]
        .as_array()
        .cloned()
        .unwrap_or_default())
}

fn found(r: &Value) -> Vec<&str> {
    r["records"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| x["id"].as_str()).collect())
        .unwrap_or_default()
}

const FACT: &str = "Deploys go through the staging queue first.";

/// A fact has source and provenance: the record names the crewmate whose token made the call and the running task its
/// pane key named, with that task's lineage, whatever the call's own arguments claim; a call from no running task
/// writes nothing.
pub(super) fn g1() -> Check {
    let (w, _) = crew()?;
    let parent = crate::crew::store::run::RunParent {
        crewmate: KAI.into(),
        task: "parent-task".into(),
    };
    let (task, key) = running(&w, PAT, |t| {
        t.run.parent = Some(parent.clone());
        t.run.depth = 1;
    })?;
    let added = agent::add(
        &w.hub,
        PAT,
        &call(
            &key,
            json!({"scope": "crewmate", "text": FACT, "task": "forged", "crewmate": KAI, "source": {"kind": "owner"}}),
        ),
    )?;
    let id = added["id"].as_str().ok_or("no id in the reply")?;
    let rec = records(&w, None)?
        .into_iter()
        .find(|r| r["id"] == id)
        .ok_or("the owner does not see the record")?;
    let src = &rec["source"];
    expect(
        src["kind"] == "agent"
            && src["crewmate"] == PAT
            && src["task"] == task.as_str()
            && src["parent"]["task"] == "parent-task"
            && src["parent"]["crewmate"] == KAI
            && src["depth"] == 1,
        || format!("the provenance is {src}"),
    )?;
    let sha = hex::encode(Sha256::digest(FACT.as_bytes()));
    expect(
        rec["sha"] == sha.as_str() && rec["ts"].as_u64().is_some_and(|t| t > 0),
        || format!("no digest or time on {rec}"),
    )?;
    let ghost = call(
        &pane::key(PAT, "no-such-task"),
        json!({"scope": "crewmate", "text": "from nowhere"}),
    );
    expect(agent::add(&w.hub, PAT, &ghost).is_err(), || {
        "a call that names no running task wrote a record".into()
    })?;
    expect(records(&w, None)?.len() == 1, || {
        "a record was written without a task".into()
    })
}

/// It is stored in the appropriate scope: each scope an agent names is one hostd computed from its group, its repository
/// and its id, a shared scope waits for the owner (the default policy) while its own is active, and a scope it is not in is
/// refused and holds nothing.
pub(super) fn g2() -> Check {
    let (w, payments) = crew()?;
    let (_, key) = running(&w, PAT, |_| {})?;
    let mut ids = vec![];
    for (scope, text) in [
        ("crewmate", "Pat keeps the staging key in the vault."),
        ("team", "Payments reviews every migration."),
        ("project", "The api repository builds with make."),
        ("crew", "Every crewmate signs its commits."),
    ] {
        let r = agent::add(
            &w.hub,
            PAT,
            &call(&key, json!({"scope": scope, "text": text})),
        )?;
        ids.push((
            scope,
            r["id"].as_str().ok_or("no id")?.to_string(),
            r["status"].clone(),
        ));
    }
    let team_key = format!("team:{payments}");
    for (name, key_of, status) in [
        ("crewmate", format!("crewmate:{PAT}"), "active"),
        ("team", team_key.clone(), "pending"),
        ("project", "project:".to_string(), "pending"),
        ("crew", "crew".to_string(), "pending"),
    ] {
        let (_, id, said) = ids.iter().find(|(s, ..)| *s == name).ok_or("missing")?;
        let rec = records(&w, None)?
            .into_iter()
            .find(|r| r["id"] == id.as_str())
            .ok_or_else(|| format!("no {name} record"))?;
        let scope = rec["scope"].as_str().unwrap_or_default();
        expect(
            scope.starts_with(&key_of) && rec["status"] == status && *said == status,
            || {
                format!(
                    "{name}: stored in {scope} as {}, the agent was told {said}",
                    rec["status"]
                )
            },
        )?;
    }
    // Listed under its own scope, and only there.
    let only_team = records(&w, Some(&team_key))?;
    expect(
        only_team.len() == 1
            && only_team[0]["text"].as_str() == Some("Payments reviews every migration."),
        || format!("the team scope holds {only_team:?}"),
    )?;
    // A scope of a group it is not in is refused and nothing is written there.
    let web = w
        .hub
        .crew
        .store
        .group_of(OUTSIDER)
        .ok_or("the outsider has no group")?;
    let before = records(&w, None)?.len();
    let refused = agent::add(
        &w.hub,
        PAT,
        &call(
            &key,
            json!({"scope": format!("team:{web}"), "text": "a fact for another team"}),
        ),
    );
    expect(refused.is_err(), || {
        "a crewmate wrote to a team it is not in".into()
    })?;
    expect(
        records(&w, None)?.len() == before && records(&w, Some(&format!("team:{web}")))?.is_empty(),
        || "a refused add left a record".into(),
    )
}

/// Authorized agents can retrieve it: a crewmate of the same group does not see the team's fact while it waits for the
/// owner, and finds it, as quoted data naming its writer, in a search and in the block of its next prompt once the owner
/// approves it.
pub(super) fn g3() -> Check {
    let (w, _) = crew()?;
    let (_, pat_key) = running(&w, PAT, |_| {})?;
    let (task, kai_key) = running(&w, KAI, |_| {})?;
    let added = agent::add(
        &w.hub,
        PAT,
        &call(&pat_key, json!({"scope": "team", "text": FACT})),
    )?;
    let id = added["id"].as_str().ok_or("no id")?;
    let ask = || {
        agent::search(
            &w.hub,
            KAI,
            &call(&kai_key, json!({"query": "deploys staging queue"})),
        )
    };
    expect(found(&ask()?).is_empty(), || {
        "a record the owner has not approved was retrieved".into()
    })?;
    owner(
        &w,
        "knowledge_decide",
        json!({"id": id, "action": "approve"}),
    )?;
    let hit = ask()?;
    expect(found(&hit) == [id], || {
        format!("the team did not find its fact: {hit}")
    })?;
    let r = &hit["records"][0];
    expect(
        r["quoted"]
            .as_str()
            .is_some_and(|q| q.contains(FACT) && q.starts_with('>'))
            && r["source"]["crewmate"] == PAT
            && r["scope"].as_str().is_some_and(|s| s.starts_with("team:")),
        || format!("{r}"),
    )?;
    let kai = w
        .hub
        .crew
        .store
        .load_crewmate(KAI)
        .map_err(|e| e.to_string())?;
    let mut next = Task::new("test", "how do deploys reach staging");
    next.id = task;
    let block = prompt::block(&w.hub, &kai, &next, crate::crew::now_s());
    expect(block.ids == [id] && block.text.contains(FACT), || {
        format!("the prompt block is {:?}", block.text)
    })
}

/// Unauthorized agents cannot: a crewmate of another group, and a task of the group's own crewmate that a stranger's text
/// started, retrieve nothing of an approved team fact, are told the scope is unknown (the answer for one that does not
/// exist), cannot write to it, and the outsider's prompt carries none of it.
pub(super) fn g4() -> Check {
    let (w, payments) = crew()?;
    let (_, pat_key) = running(&w, PAT, |_| {})?;
    let added = agent::add(
        &w.hub,
        PAT,
        &call(&pat_key, json!({"scope": "team", "text": FACT})),
    )?;
    let id = added["id"].as_str().ok_or("no id")?;
    owner(
        &w,
        "knowledge_decide",
        json!({"id": id, "action": "approve"}),
    )?;
    let team = format!("team:{payments}");
    // Sanity: an authorized reader does find it, so the refusals below are not an empty store.
    let (_, kai_key) = running(&w, KAI, |_| {})?;
    let kai = agent::search(
        &w.hub,
        KAI,
        &call(&kai_key, json!({"query": "deploys staging"})),
    )?;
    expect(found(&kai) == [id], || {
        "the team's own member cannot read it".into()
    })?;

    let (_, out_key) = running(&w, OUTSIDER, |_| {})?;
    let by_query = agent::search(
        &w.hub,
        OUTSIDER,
        &call(&out_key, json!({"query": "deploys staging queue"})),
    )?;
    expect(found(&by_query).is_empty(), || {
        format!("an outsider found it: {by_query}")
    })?;
    let e = agent::search(&w.hub, OUTSIDER, &call(&out_key, json!({"scope": team})))
        .err()
        .ok_or("an outsider searched the team's scope by its key")?;
    expect(e.contains("unknown scope"), || e.clone())?;
    // Its own "team" is its own group's, which holds nothing of Payments'.
    let own = agent::search(&w.hub, OUTSIDER, &call(&out_key, json!({"scope": "team"})))?;
    expect(found(&own).is_empty(), || {
        format!("an outsider's team scope held it: {own}")
    })?;
    let before = records(&w, None)?.len();
    let e = agent::add(
        &w.hub,
        OUTSIDER,
        &call(
            &out_key,
            json!({"scope": team, "text": "planted by an outsider"}),
        ),
    )
    .err()
    .ok_or("an outsider wrote to the team")?;
    expect(
        e.contains("unknown scope") && records(&w, None)?.len() == before,
        || e.clone(),
    )?;
    let outsider = w
        .hub
        .crew
        .store
        .load_crewmate(OUTSIDER)
        .map_err(|e| e.to_string())?;
    let block = prompt::block(
        &w.hub,
        &outsider,
        &Task::new("test", "deploys staging queue"),
        crate::crew::now_s(),
    );
    expect(block.ids.is_empty() && !block.text.contains(FACT), || {
        block.text.clone()
    })?;

    // A task of Kai that a stranger's text started reads its own scope only, so the team's fact is not its to know.
    let (_, tainted_key) = running(&w, KAI, |t| {
        t.no_auto = true;
        t.run.taint = Some(Taint::no_auto("github"));
    })?;
    let tainted = agent::search(
        &w.hub,
        KAI,
        &call(&tainted_key, json!({"query": "deploys staging queue"})),
    )?;
    expect(found(&tainted).is_empty(), || {
        format!("a task a stranger's text started read the team's fact: {tainted}")
    })
}
