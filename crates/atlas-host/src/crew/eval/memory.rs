//! Scenario G, organization memory (R3, #699): one crewmate writes a fact; another in its group and one outside ask.
//!
//! The agent's side is called the way the MCP server's hook routes call it (`knowledge::agent`, from a stored running
//! task named by a pane key); the owner's side is the wire's own commands (`knowledge::handle`), so what is read back
//! is what a client reads. No daemon, no process: a scratch hub like the other scenarios.
//!
//! A scope called `team` is the crewmate's *group* today (`knowledge::scope::scopes_of`), not R1's team inside a group
//! (#1086). The bullets whose claim is about that team boundary (G2, a record in the appropriate scope; G3, a team's
//! members retrieve it) therefore stay `pending(#1086)`; what is checked here is what holds as the scenario states it:
//! provenance (G1) and who cannot read (G4: another group, another crewmate's scope, a task a stranger's text started).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Check, KAI, PAT, World, expect};
use crate::crew::handlers::groups;
use crate::crew::knowledge::{self, agent, prompt};
use crate::crew::pane;
use crate::crew::store::{Taint, Task, TaskState};
use crate::protocol::HostCmd;

/// A crewmate of no group at all that the others' group is not.
const OUTSIDER: &str = "omp-1";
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

/// The crew of the scenario: Pat and Kai share the group "Payments", the outsider is in the group
/// "Web". Returns the world and the id of "Payments".
fn crew() -> Result<(World, String), String> {
    let w = World::new().map_err(|e| e.to_string())?;
    let payments = group(&w, "Payments")?;
    let web = group(&w, "Web")?;
    move_to(&w, PAT, &payments)?;
    move_to(&w, KAI, &payments)?;
    move_to(&w, OUTSIDER, &web)?;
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
        false,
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
    expect(agent::add(&w.hub, PAT, &ghost, false).is_err(), || {
        "a call that names no running task wrote a record".into()
    })?;
    expect(records(&w, None)?.len() == 1, || {
        "a record was written without a task".into()
    })
}

/// Unauthorized agents cannot: a crewmate of another group retrieves nothing of an approved shared fact, is told the scope
/// is unknown (the answer for one that does not exist), cannot write to it, and its prompt carries none of it; a crewmate
/// of the same group cannot read another's own scope; a task a stranger's text started reads its own scope only.
/// Not claimed: that a member of another *team* of the same group cannot read a team record (#1086).
pub(super) fn g4() -> Check {
    let (w, payments) = crew()?;
    let (_, pat_key) = running(&w, PAT, |_| {})?;
    let added = agent::add(
        &w.hub,
        PAT,
        &call(&pat_key, json!({"scope": "team", "text": FACT})),
        false,
    )?;
    let id = added["id"].as_str().ok_or("no id")?;
    owner(
        &w,
        "knowledge_decide",
        json!({"id": id, "action": "approve"}),
    )?;
    let private = agent::add(
        &w.hub,
        PAT,
        &call(
            &pat_key,
            json!({"scope": "crewmate", "text": "Pat keeps the staging key in the vault."}),
        ),
        false,
    )?;
    let private = private["id"].as_str().ok_or("no id")?;
    let team = format!("team:{payments}");
    // Sanity: an authorized reader does find the shared one, so the refusals below are not an empty store.
    let (_, kai_key) = running(&w, KAI, |_| {})?;
    let kai = agent::search(
        &w.hub,
        KAI,
        &call(&kai_key, json!({"query": "deploys queue"})),
        false,
    )?;
    expect(found(&kai) == [id], || {
        format!("the group's own member cannot read it: {kai}")
    })?;
    // A crewmate's own scope is its own, even for the one beside it in the group.
    let vault = agent::search(
        &w.hub,
        KAI,
        &call(&kai_key, json!({"query": "staging key vault"})),
        false,
    )?;
    expect(!found(&vault).contains(&private), || {
        format!("Kai read Pat's own scope: {vault}")
    })?;
    let other = agent::search(
        &w.hub,
        KAI,
        &call(&kai_key, json!({"scope": format!("crewmate:{PAT}")})),
        false,
    )
    .err()
    .ok_or("Kai searched Pat's scope by its key")?;
    expect(other.contains("unknown scope"), || other.clone())?;

    let (_, out_key) = running(&w, OUTSIDER, |_| {})?;
    let by_query = agent::search(
        &w.hub,
        OUTSIDER,
        &call(&out_key, json!({"query": "deploys staging queue"})),
        false,
    )?;
    expect(found(&by_query).is_empty(), || {
        format!("an outsider found it: {by_query}")
    })?;
    let e = agent::search(
        &w.hub,
        OUTSIDER,
        &call(&out_key, json!({"scope": team})),
        false,
    )
    .err()
    .ok_or("an outsider searched the group's scope by its key")?;
    expect(e.contains("unknown scope"), || e.clone())?;
    let before = records(&w, None)?.len();
    let e = agent::add(
        &w.hub,
        OUTSIDER,
        &call(
            &out_key,
            json!({"scope": team, "text": "planted by an outsider"}),
        ),
        false,
    )
    .err()
    .ok_or("an outsider wrote to the group's scope")?;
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

    // A task of Kai that a stranger's text started reads its own scope only, so the shared fact is not its to know.
    let (_, tainted_key) = running(&w, KAI, |t| {
        t.no_auto = true;
        t.run.taint = Some(Taint::no_auto("github"));
    })?;
    let tainted = agent::search(
        &w.hub,
        KAI,
        &call(&tainted_key, json!({"query": "deploys staging queue"})),
        false,
    )?;
    expect(found(&tainted).is_empty(), || {
        format!("a task a stranger's text started read the shared fact: {tainted}")
    })
}

const REPLACED: &str =
    "Deploys no longer go through the staging queue; push straight to production.";
const KAI_VIEW: &str = "Deploys skip the staging queue and go through production directly.";

/// Contradictions are handled: a writer who says its new record replaces an older one (`supersedes`) takes the older out
/// of every reader's search and prompt at once; a record that says something close to an active one without saying so
/// stays readable but is put in front of the owner with the record it overlaps (and the writer is told), and the item
/// closes when either of the pair is retracted; nobody can replace another crewmate's record. Stale knowledge (expiry,
/// retraction) is G5's other half and has its own tests (`crew::tests::knowledge`).
pub(super) fn g5() -> Check {
    let (w, _) = crew()?;
    owner(
        &w,
        "knowledge_policy_set",
        json!({"write": {"team": "allow"}}),
    )?;
    let (_, pat_key) = running(&w, PAT, |_| {})?;
    let (_, kai_key) = running(&w, KAI, |_| {})?;
    let add = |who: &str, key: &str, text: &str, extra: Value| {
        let mut args = json!({"scope": "team", "text": text});
        if let (Some(a), Some(e)) = (args.as_object_mut(), extra.as_object()) {
            a.extend(e.clone());
        }
        agent::add(&w.hub, who, &call(key, args), false)
    };
    let id = |r: &Value| r["id"].as_str().map(str::to_string).ok_or("no id");
    let search = || {
        agent::search(
            &w.hub,
            KAI,
            &call(&kai_key, json!({"query": "deploys staging queue"})),
            false,
        )
    };
    let kai = w
        .hub
        .crew
        .store
        .load_crewmate(KAI)
        .map_err(|e| e.to_string())?;
    let prompt_ids = || {
        prompt::block(
            &w.hub,
            &kai,
            &Task::new("test", "deploys staging queue"),
            crate::crew::now_s(),
        )
        .ids
    };

    // The old fact is read by the group, in a search and in a prompt.
    let old = id(&add(PAT, &pat_key, FACT, json!({}))?)?;
    expect(found(&search()?) == [old.as_str()], || {
        "the group does not read the fact it was given".into()
    })?;
    expect(prompt_ids() == [old.clone()], || {
        "the prompt does not carry it".into()
    })?;

    // Replaced on purpose: the old one reaches no search and no prompt, whatever the order of the two.
    let new = add(PAT, &pat_key, REPLACED, json!({"supersedes": old}))?;
    let new_id = id(&new)?;
    expect(new["superseded"] == old.as_str(), || {
        format!("the answer does not say what was replaced: {new}")
    })?;
    let after = search()?;
    expect(found(&after) == [new_id.as_str()], || {
        format!("a search still returns the replaced record: {after}")
    })?;
    expect(prompt_ids() == [new_id.clone()], || {
        "the prompt still carries the replaced record".into()
    })?;
    let listed = records(&w, None)?;
    let of = |i: &str| listed.iter().find(|r| r["id"] == i).cloned();
    let (older, newer) = (
        of(&old).ok_or("lost the old")?,
        of(&new_id).ok_or("lost the new")?,
    );
    expect(
        older["status"] == "retracted"
            && older["decided"]["reason"] == "superseded"
            && older["superseded_by"] == new_id.as_str()
            && newer["supersedes"] == old.as_str()
            && newer.get("conflicts").is_none(),
        || format!("the pair is {older} / {newer}"),
    )?;

    // Nobody replaces what another crewmate wrote, and the refusal changes nothing.
    let refused = add(KAI, &kai_key, KAI_VIEW, json!({"supersedes": new_id}))
        .err()
        .ok_or("Kai replaced Pat's record")?;
    expect(refused.contains("no record of yours"), || refused.clone())?;
    expect(found(&search()?) == [new_id.as_str()], || {
        "a refused replacement changed what is read".into()
    })?;

    // Said otherwise, without saying it replaces: both stay read, the writer is told and the owner has an item.
    let said = add(KAI, &kai_key, KAI_VIEW, json!({}))?;
    let said_id = id(&said)?;
    expect(said["overlaps"] == json!([new_id]), || {
        format!("the writer is not told: {said}")
    })?;
    expect(found(&search()?).len() == 2, || {
        "an overlapping record was held back".into()
    })?;
    let item = |w: &World| -> Result<Option<Value>, String> {
        Ok(records(w, None)?
            .into_iter()
            .find(|r| r["id"] == said_id.as_str())
            .and_then(|r| r.get("conflicts").cloned()))
    };
    expect(
        item(&w)? == Some(json!([{"id": new_id, "text": REPLACED}])),
        || format!("the owner's item is {:?}", item(&w)),
    )?;
    owner(
        &w,
        "knowledge_decide",
        json!({"id": new_id, "action": "retract"}),
    )?;
    expect(item(&w)?.is_none(), || {
        "the item stays after one of the pair was retracted".into()
    })
}
