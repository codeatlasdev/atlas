//! Scenario G, organization memory (R3, #699): one crewmate writes a fact; another in its team and ones outside ask.
//!
//! The agent's side is called the way the MCP server's hook routes call it (`knowledge::agent`, from a stored running
//! task named by a pane key); the owner's side is the wire's own commands (`knowledge::handle`), so what is read back
//! is what a client reads. No daemon, no process: a scratch hub like the other scenarios.
//!
//! A scope called `team` is R1's team (`CrewStore::team_of`, #1086), not the group the team is in: the world has a
//! group "Payments" with two teams and a crewmate in neither, and a second group. What is checked: provenance (G1), where a
//! record is stored (G2: the writer's team, repository, own scope and the crew, never the group), who retrieves it (G3:
//! the members of that team, by search, by key and in the prompt; the team's door opens and closes with membership) and
//! who cannot (G4: another team of the same group, no team, another group, another crewmate's scope, a task a
//! stranger's text started).

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Check, KAI, PAT, World, expect};
use crate::crew::handlers::{groups, org};
use crate::crew::knowledge::{self, agent, prompt};
use crate::crew::pane;
use crate::crew::store::{Taint, Task, TaskState};
use crate::protocol::HostCmd;

/// A crewmate of another group ("Web") and of a team in it.
const OUTSIDER: &str = "omp-1";
/// A crewmate of the group "Payments" and of its other team, "Ledger".
const NEIGHBOR: &str = "codex-1";
/// A crewmate of the group "Payments" and of no team.
const LONER: &str = "opencode-1";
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

fn org_cmd(w: &World, cmd: &str, args: Value) -> Result<Value, String> {
    org::handle(&w.hub, host(cmd, args)?, OWNER).map_err(String::from)
}

/// Create the team `name` in `group`, and put each of `members` (already in the group) in it. Returns its id.
fn team(w: &World, group: &str, name: &str, members: &[&str]) -> Result<String, String> {
    let t = org_cmd(w, "team_create", json!({"group": group, "name": name}))?;
    let id = t["id"].as_str().ok_or("no team id")?.to_string();
    for m in members {
        join(w, m, Some(&id))?;
    }
    Ok(id)
}

/// Put a crewmate in `team` (`None`: in no team).
fn join(w: &World, crewmate: &str, team: Option<&str>) -> Check {
    org_cmd(w, "crewmate_org_set", json!({"id": crewmate, "team": team})).map(|_| ())
}

/// The crew of the scenario: the group "Payments" holds Pat and Kai in the team "Reviewers", the neighbour in its other
/// team "Ledger", and the loner in no team; the outsider is in the group "Web" and in its team "Frontend".
/// Returns the world, the id of "Payments" and the id of "Reviewers".
fn crew() -> Result<(World, String, String), String> {
    let w = World::new().map_err(|e| e.to_string())?;
    let payments = group(&w, "Payments")?;
    let web = group(&w, "Web")?;
    for m in [PAT, KAI, NEIGHBOR, LONER] {
        move_to(&w, m, &payments)?;
    }
    move_to(&w, OUTSIDER, &web)?;
    let reviewers = team(&w, &payments, "Reviewers", &[PAT, KAI])?;
    team(&w, &payments, "Ledger", &[NEIGHBOR])?;
    team(&w, &web, "Frontend", &[OUTSIDER])?;
    Ok((w, payments, reviewers))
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
    let (w, ..) = crew()?;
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

/// Unauthorized agents cannot: a crewmate of another team of the same group, one in no team and one of another group
/// retrieve nothing of an approved team fact, are told the scope is unknown (the answer for one that does not exist),
/// cannot write to it, and their prompts carry none of it; a crewmate of the same team cannot read another's own scope;
/// a task a stranger's text started reads its own scope only.
pub(super) fn g4() -> Check {
    let (w, _, reviewers) = crew()?;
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
    let team = format!("team:{reviewers}");
    // Sanity: an authorized reader does find the shared one, so the refusals below are not an empty store.
    let (_, kai_key) = running(&w, KAI, |_| {})?;
    let kai = agent::search(
        &w.hub,
        KAI,
        &call(&kai_key, json!({"query": "deploys queue"})),
        false,
    )?;
    expect(found(&kai) == [id], || {
        format!("the team's own member cannot read it: {kai}")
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

    // Whoever is not in the team: a crewmate of the team beside it in the same group, one of the group in no team (it has
    // no `team` scope at all) and one of another group.
    for who in [NEIGHBOR, LONER, OUTSIDER] {
        let (_, key) = running(&w, who, |_| {})?;
        let by_query = agent::search(
            &w.hub,
            who,
            &call(&key, json!({"query": "deploys staging queue"})),
            false,
        )?;
        expect(found(&by_query).is_empty(), || {
            format!("{who} found it: {by_query}")
        })?;
        let e = agent::search(&w.hub, who, &call(&key, json!({"scope": team})), false)
            .err()
            .ok_or_else(|| format!("{who} searched the team's scope by its key"))?;
        expect(e.contains("unknown scope"), || e.clone())?;
        let before = records(&w, None)?.len();
        let e = agent::add(
            &w.hub,
            who,
            &call(
                &key,
                json!({"scope": team, "text": "planted by a stranger"}),
            ),
            false,
        )
        .err()
        .ok_or_else(|| format!("{who} wrote to the team's scope"))?;
        expect(
            e.contains("unknown scope") && records(&w, None)?.len() == before,
            || e.clone(),
        )?;
        let reader = w
            .hub
            .crew
            .store
            .load_crewmate(who)
            .map_err(|e| e.to_string())?;
        let block = prompt::block(
            &w.hub,
            &reader,
            &Task::new("test", "deploys staging queue"),
            crate::crew::now_s(),
        );
        expect(block.ids.is_empty() && !block.text.contains(FACT), || {
            format!("{who}: {}", block.text)
        })?;
    }
    // A crewmate of no team is not even offered the kind.
    let (_, loner_key) = running(&w, LONER, |_| {})?;
    let e = agent::add(
        &w.hub,
        LONER,
        &call(&loner_key, json!({"scope": "team", "text": "no team"})),
        false,
    )
    .err()
    .ok_or("a crewmate of no team wrote to `team`")?;
    expect(e.contains("unknown scope"), || e.clone())?;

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

const REPO: &str = "https://github.com/acme/payments";

/// It is stored in the appropriate scope: what a crewmate writes to `team` is the record of its **team** (R1), not of
/// the group the team is in, the record of `project` is its repository's, `crewmate` its own and `crew` everyone's; the
/// owner reads each under that key, the scope list offers the team under the team's name and the group is no scope; a
/// crewmate that leaves the team no longer writes to it.
pub(super) fn g2() -> Check {
    let (w, payments, reviewers) = crew()?;
    let mut pat = w
        .hub
        .crew
        .store
        .load_crewmate(PAT)
        .map_err(|e| e.to_string())?;
    pat.project = Some(crate::crew::store::ProjectRef::Git {
        url: REPO.into(),
        branch: None,
    });
    w.hub
        .crew
        .store
        .save_crewmate(&pat)
        .map_err(|e| e.to_string())?;
    let (_, key) = running(&w, PAT, |_| {})?;
    for (scope, stored) in [
        ("team", format!("team:{reviewers}")),
        ("project", format!("project:{REPO}")),
        ("crewmate", format!("crewmate:{PAT}")),
        ("crew", "crew".to_string()),
    ] {
        let text = format!("{FACT} ({scope})");
        let added = agent::add(
            &w.hub,
            PAT,
            &call(&key, json!({"scope": scope, "text": text})),
            false,
        )?;
        let id = added["id"].as_str().ok_or("no id")?;
        let there = records(&w, Some(&stored))?;
        expect(
            there
                .iter()
                .any(|r| r["id"] == id && r["scope"] == stored.as_str()),
            || format!("`{scope}` is not stored as {stored}: {there:?}"),
        )?;
    }
    expect(
        records(&w, Some(&format!("team:{payments}")))?.is_empty(),
        || "a record of Pat's team is stored under the group".into(),
    )?;
    let offered = owner(&w, "knowledge_list", json!({}))?["scopes"].clone();
    let named = |key: &str| {
        offered
            .as_array()
            .and_then(|a| a.iter().find(|s| s["scope"] == key))
            .map(|s| s["label"].clone())
    };
    expect(
        named(&format!("team:{reviewers}")) == Some(json!("Reviewers")),
        || format!("the team is not offered by its name: {offered}"),
    )?;
    expect(named(&format!("team:{payments}")).is_none(), || {
        format!("the group is offered as a scope: {offered}")
    })?;
    let refused = owner(
        &w,
        "knowledge_add",
        json!({"scope": format!("team:{payments}"), "text": "to the group"}),
    );
    expect(refused.is_err(), || {
        "the owner wrote a record to a group's id".into()
    })?;

    // Out of the team, the crewmate has no team scope to write to.
    join(&w, PAT, None)?;
    let e = agent::add(
        &w.hub,
        PAT,
        &call(&key, json!({"scope": "team", "text": "after leaving"})),
        false,
    )
    .err()
    .ok_or("a crewmate that left its team still wrote to it")?;
    expect(e.contains("unknown scope"), || e.clone())
}

/// Authorized agents can retrieve it: once the owner approves a team's record, every member of that team finds it by
/// search, by `team` and by its key, and in its prompt; the same for what is written to the crew;
/// before the approval nobody does; the door is the membership, so a crewmate that joins the team reads it and one that
/// leaves no longer does.
pub(super) fn g3() -> Check {
    let (w, _, reviewers) = crew()?;
    let (_, pat_key) = running(&w, PAT, |_| {})?;
    let added = agent::add(
        &w.hub,
        PAT,
        &call(&pat_key, json!({"scope": "team", "text": FACT})),
        false,
    )?;
    let id = added["id"].as_str().ok_or("no id")?.to_string();
    let (_, kai_key) = running(&w, KAI, |_| {})?;
    let ask = json!({"query": "deploys staging queue"});
    let by = |w: &World, who: &str, key: &str, args: Value| -> Result<bool, String> {
        Ok(found(&agent::search(&w.hub, who, &call(key, args), false)?).contains(&id.as_str()))
    };
    expect(!by(&w, KAI, &kai_key, ask.clone())?, || {
        "a record that waits for the owner was retrieved".into()
    })?;
    owner(
        &w,
        "knowledge_decide",
        json!({"id": id, "action": "approve"}),
    )?;
    let team = format!("team:{reviewers}");
    for (who, key) in [(KAI, &kai_key), (PAT, &pat_key)] {
        for args in [
            ask.clone(),
            json!({"scope": "team"}),
            json!({"scope": team}),
        ] {
            expect(by(&w, who, key, args.clone())?, || {
                format!("{who} did not retrieve the team's record with {args}")
            })?;
        }
        let reader = w
            .hub
            .crew
            .store
            .load_crewmate(who)
            .map_err(|e| e.to_string())?;
        let block = prompt::block(
            &w.hub,
            &reader,
            &Task::new("test", "deploys staging queue"),
            crate::crew::now_s(),
        );
        expect(block.ids.contains(&id) && block.text.contains(FACT), || {
            format!("the record is not in {who}'s prompt: {}", block.text)
        })?;
    }

    // The crew's record reaches everyone.
    owner(
        &w,
        "knowledge_policy_set",
        json!({"write": {"crew": "allow"}}),
    )?;
    let crew_fact = agent::add(
        &w.hub,
        PAT,
        &call(
            &pat_key,
            json!({"scope": "crew", "text": "Releases are cut on Tuesdays."}),
        ),
        false,
    )?;
    let crew_id = crew_fact["id"].as_str().ok_or("no id")?.to_string();
    for who in [KAI, NEIGHBOR, LONER, OUTSIDER] {
        let (_, key) = running(&w, who, |_| {})?;
        let seen = agent::search(
            &w.hub,
            who,
            &call(&key, json!({"query": "releases tuesdays"})),
            false,
        )?;
        expect(found(&seen).contains(&crew_id.as_str()), || {
            format!("{who} did not retrieve the crew's record: {seen}")
        })?;
    }

    // Membership is the door: the neighbour joins the team (it is of the same group already) and reads, then leaves.
    let (_, neighbor_key) = running(&w, NEIGHBOR, |_| {})?;
    expect(!by(&w, NEIGHBOR, &neighbor_key, ask.clone())?, || {
        "a crewmate of another team retrieved the record".into()
    })?;
    join(&w, NEIGHBOR, Some(&reviewers))?;
    expect(by(&w, NEIGHBOR, &neighbor_key, ask.clone())?, || {
        "a crewmate that joined the team cannot retrieve its record".into()
    })?;
    join(&w, NEIGHBOR, None)?;
    expect(!by(&w, NEIGHBOR, &neighbor_key, ask)?, || {
        "a crewmate that left the team still retrieves its record".into()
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
    let (w, _, _) = crew()?;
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
