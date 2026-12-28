# Organization: teams, charters and reports_to inside a group

Design note for [#698](https://github.com/codeatlasdev/atlas/issues/698) (R1), the first item of the roadmap milestone "Roadmap: Atlas Crew autonomous organizations" ([#673](https://github.com/codeatlasdev/atlas/issues/673)). It builds on [crew-groups.md](crew-groups.md) (#804 to #807, #685), the policy files of A1 (#681) and delegation (W2, #694), and it is the contract R3 (organization memory), R5 (routing, a coordinator) and R6 (the architect) read. Same seven fields as every recommendation in [recommended-architecture.md](recommended-architecture.md). Code references are to `main` at `3c05edc1` (1.5.0-alpha.29 plus #953 and #954); `crew/` is `crates/atlas-host/src/crew/`.

## Decisions

1. **The group is the organization.** There is no `organization.json`. The issue's file predates Q2's revision ([open-questions.md](open-questions.md), Q2): a server hosts several groups, and "one server is one organization" is no longer true. The group file already holds the organization's name, and gains one optional key, `mission` (a sentence, at most 500 characters; rule 1 of crew-groups.md, `max_agents` was added the same way). The word stays **group** in every surface ([#804's decision](crew-groups.md)); the user-facing nouns of this item are **team** (pt-BR: **equipe**), **charter** (**carta**, a crewmate's own mission, owned paths and escalation) and **reports to** (**reporta a**).
2. **A team is a new entity inside a group, never a group.** It is a file under the group's own directory (`groups/<group id>/teams/<team id>.json`). A team never crosses groups, has no team inside it (one level: the hierarchy is `reports_to`, which is richer than a tree of departments and already needed), and **a crewmate is in at most one team**. The sentence in crew-groups.md that calls a team "the tool for overlap" is corrected there: overlap is expressed by `reports_to` and delegation rules, not by several teams.
3. **Teams exist only in real groups.** The default group has no file and no directory, so it has no team (a team needs a home to be deleted with, exported with and named in). A crewmate of the default group can still have a charter and a `reports_to` (both are on its own side and only need "same group", and `None` equals `None`). To use teams, make a group and move the crewmates in: one `group_create` and one `crewmate_set_group` each, the actions the owner already knows.
4. **Everything about a crewmate's place is one file on the crewmate's side**, `crew/<id>/org.json`: `{team?, reports_to?, charter?: {mission?, owns?, escalation?}}`. Membership stays where #804 put it (rule 4): deleting a crewmate and moving it are one-file operations. It is not `group.json` (that file is rewritten whole by `assign_group`, `crew/store/groups.rs:477`, and would drop the new keys) and never `crewmate.json` (rule 5, a rolled-back hostd rewrites it).
5. **Validity is decided on read, nothing cascades.** `org_of(crewmate)` returns a `team` only if the team's file exists in the crewmate's *current* group, and a `reports_to` only if the manager exists, is in the same group, is not the crewmate, and is not on a cycle. Anything else reads as absent and is left in the file. A move to another group, a manager's deletion, a team's deletion by a rolled-back hostd: each leaves the file as it is and the entity reads as unattached, which is also what makes a rollback safe (acceptance 1). Moving back reactivates the old place; ids are random and never reused, so nothing can be captured by a stranger. The commands refuse to *write* what would not read back (cross-group, cycle, too deep).
6. **`reports_to` implies no delegation rule** (new question Q26, decided). Structure is not authority: delegation stays decided in one file by one reader (`policy::delegation`, the crew file, `route.rs:165-171`), with Q4's default (hold) and the owner's `allow` pairs. Reasons: (a) drawing an edge would become a security act without a card or a policy audit line; (b) delegation is directed per pair and goes up (escalate to the manager) as often as down (assign to a report), while `reports_to` is one edge; (c) a rolled-back hostd does not read `org.json`, so a derived allowance would vanish while a client still shows it, the confusion rule 5 exists to avoid; (d) a prompt-injected agent's reach would grow with every edge the owner draws. The desktop editor shows the current decision for the pair next to the "Reports to" field and offers one explicit button, "Let <name> hand work to <manager> without asking", that writes a normal pair into the crew's `delegation` section (audited as `config_changed {field: "policy"}`). R6's proposal includes the explicit pairs next to the edges, and the owner approves both at once.
7. **A team policy is one more file in A1's list**, `policy/teams/<team id>.json`, the same `rule::File`, read for every member in `PolicyStore::files_for` (`crew/policy/mod.rs:460`) between the project's and the crewmate's file. It carries `rules` and `budget`; `egress` (a per-Linux-user chain), `notify`, `delegation` and the crew-only flags are refused there. Composition is A1's: **the most restrictive matching rule wins** across defaults, crew, project, team, crewmate and the repository's own rules; a team can add restrictions and can loosen only what no deny or hold names; rails are untouched. The budget is the narrower of crew, team and crewmate, field by field (`Limits::tightest`, `crew/budget/mod.rs:171`).
8. **Lineage needs no new code.** A delegation copies the parent's `deny` and `hold` rules from `restrictions(who)` (`policy/mod.rs:500`), which reads `files_for`; the team file is in it, so a child is bound by its parent's team policy for as long as it lives (`run.inherited`, `delegation/lineage.rs:46`) and by its own team's through its own `files_for`. The most restrictive of both wins, as today.
9. **The charter is owner-written text that hostd renders; it is never a permission.** `owns` is advisory in R1 (a hold rule for "outside the owned paths" needs negation `Match` has not got, and principle 1 says model-readable text is never authority); R5 uses it as a routing input. Only the owner writes it (`crew.org.forbidden` for a `crewmate:<id>` connection, like `crew.group.forbidden`, `crew/handlers/groups.rs:26`): an agent that can rename itself (`set_profile`) cannot touch where it sits.
10. **The org graph is a view, not the model** (RFC 17.5). It joins three things clients already hold: the structure (`group_list.teams`, `crewmate_list.org`), the state and current work (`crewmate_list`, tasks), and the delegations in flight (tasks with `run.parent`). No new push event: a team change is `group_changed`, a crewmate's place is `crewmate_updated`.

## Exists

- **Groups** (`crew/store/groups.rs`): a file per group with unknown keys kept in `extra` (`:45`), one writer lock `CHANGES` (`:40`), membership on the crewmate's side (`:436`, `group_of` `:425`), a delete refused while the group has members (`:408`), a directory the group owns (`groups/<id>/`, removed with it, `:417`) that already holds instructions, secrets, defaults and status (`store/group_config.rs`). `group_json` already forwards every key of the file (`handlers/groups.rs:94`).
- **Policy as data** (`crew/policy/mod.rs`): three scopes (`Scope`, `:87`), `files_for` (`:460`) feeding `verdict` (`:517`), `label` and `restrictions` (`:500`); `Who` (`:125`) built by `approval::who_of` (`crew/approval.rs:723`); `crew_policy_get` and `crew_policy_set` choose the scope by name (`handlers/policy.rs:25`), phone `read` only (`mobile/mod.rs:619-620`). Budgets narrow by file (`Limits::tightest`, `crew/budget/mod.rs:171`; read through `budget::limits`, `:299`).
- **Delegation** (`crew/delegation/`): pair rules by crewmate id in the crew file (`policy/delegation.rs`), default hold, the most restrictive wins (`decide`, `:104`); depth 3 and cycles refused (`route.rs:112-123`); a copy of the lineage's restrictions kept with the child (`lineage.rs:46`). Delegations are tasks with `run.parent`.
- **The prompt** starts with the group's instructions, whole, before the role (`runner/prompt.rs:124`, `task_prompt` `:330`); `text::clean_name` makes another crewmate's name safe to quote (`delegation/text.rs:15`).
- **Clients**: group sections with the server named (`apps/desktop/src/lib/crew/groups.ts`, `apps/mobile/lib/features/crew/crew_groups.dart`), the board and the attention view (`crewView.svelte.ts`), the crewmate settings dialog and the phone profile screen.

## Missing

- Teams, charters, `reports_to`, a mission on the group, and a team policy: none exists on disk, on the wire or in a screen.
- A place a task's prompt learns where its crewmate sits (team, manager, reports, charter).
- One view where the owner sees the organization, its teams, its agents and what each is doing (Scenario H, RFC 29).
- An API R3, R5 and R6 can call without each reading raw files: the team of a crewmate, the members of a team, the manager and reports of a crewmate.

## Why

#801 showed one server holding the crews of several projects; inside one project a crew of six or more already has roles (builder, reviewer, triager) the owner keeps in his head. Without structure on disk, hostd cannot tell a reviewer's call from a builder's for a policy that is about the *role* (a reviewer that may never push, a release team that may never run `bun run deploy`), the prompt cannot tell an agent who to escalate to, delegation cards cannot say "from your team", R5 has nothing to route by, and R6 has no shape to propose. And Scenario H (the owner sees organization, teams, agents and current work in one place) cannot be answered by a flat list.

## On-disk layout

```text
<hostd dir>/
  groups/
    <group id>.json                      + optional key "mission"                                (#698)
    <group id>/
      teams/<team id>.json               a team file, 0600, written only by hostd                (#698)
  crew/
    <crewmate id>/
      org.json                           {team?, reports_to?, charter?}, 0600, absent = none     (#698)
    policy/
      teams/<team id>.json               a team's policy: the same File as the crew's            (#698)
```

**Team file**: `{"id", "name", "mission"?, "created_at", ...keys later items add}`. `id` is `paths::new_id()` (random 128 bit, UUIDv4-shaped, 36 characters of `[0-9a-f-]`, the file's name without `.json`, never reused, never changes), the same shape as a group's and a crewmate's, so it passes `valid_id` (`store/groups.rs:162`) and is safe as a path component and in a policy file name. `name`: 1 to 40 characters trimmed, no control characters, unique in its group without regard to case. `mission`: at most 500 characters. At most 20 teams per group. Unknown keys survive a rewrite (`extra`, rule 2). The group is the directory, not a key, so a copied file cannot disagree with its place; a file whose `id` is not its name is not that team.

**`org.json`**: `team` (a team id), `reports_to` (a crewmate id) and `charter {mission?: ≤500 chars, owns?: ≤20 globs of ≤200 chars, escalation?: ≤1000 chars}`. Unknown keys survive. The file is removed when it holds nothing. Written atomically (`paths::write_private`), under `CHANGES`, through `with_live_dir` (the check that keeps a deleted crewmate's directory from coming back, `store/mod.rs:977`).

**`reports_to` rules** (writes only; reads are rule 5): the manager is a crewmate of this server in the crewmate's group (`crew.org.cross_group`), not itself (`crew.org.self`), the new edge closes no cycle (`crew.org.cycle {chain}`) and no chain gets longer than 8 (`crew.org.too_deep`; it bounds every walk R5's escalation will make). A `team` must exist in the crewmate's group (`crew.team.not_found`); a crewmate with no group gets `crew.org.no_group`.

**Team policy file**: `rule::File` (`version`, `rules`, `budget`), 0600 in a 0700 folder, via `PolicyStore::save`. `Scope::Team(id)` joins `Crew`, `Project` and `Crewmate`; `Hit.scope` is `"team"` so the card, the audit line (`rule`, `scope`) and the agent's feedback say where the rule came from. A team policy file that exists and cannot be read **holds every call of its members** (`policy.unreadable`, fail closed as for the other scopes), and only while the team exists and the crewmate is in it. Hostd never deletes a team policy file (a team delete, a group delete): team ids are never reused, so the file left behind binds nobody (`team_of` reads a crewmate as a member only of a team whose file is in its current group) and the owner's rules stay recoverable. A crewmate whose place cannot be read (`try_team_of`: `org.json`, membership or the team file exists and fails) holds the same way as an unreadable policy file, because the team's rules might apply. From a `phone:` origin, taking a crewmate out of a team (`crewmate_org_set` with another `team`, `crewmate_set_group`) or deleting a team that has rules or a budget is refused with `crew.org.policy_bound {team}`: a phone may put a crewmate under more rules, never fewer. Each team and place change is audited with `by` and `actor`, and every writer of a policy file reads, edits and writes it under one `PolicyStore` lock.

## The API R3, R5 and R6 call

In `crew/store/org.rs`, methods of `CrewStore`, all reading validated state (rule 5):

| Call | Answers |
|---|---|
| `load_team(team_id) -> Option<Team>` | the team with its group (found by the directory; at most a stat per group) |
| `list_teams(group_id) -> Vec<Team>` | a group's teams, oldest first |
| `team_of(crewmate_id) -> Option<String>` | the crewmate's team id, **the one authorization R3 asks**: a knowledge record scoped to team T is readable by crewmate C exactly when `team_of(C) == Some(T)` |
| `team_members(team_id) -> Vec<String>` | member ids, sorted |
| `org_of(crewmate_id) -> Org` | `{team, reports_to, charter}` as validated |
| `reports_of(crewmate_id) -> Vec<String>` | direct reports |
| `manager_chain(crewmate_id) -> Vec<String>` | managers up to the root, at most 8 |
| `org_snapshot() -> OrgSnapshot` | all of the above for every crewmate at once, one pass over the files (what the listings use, so a list of N crewmates is not N walks) |

**The team id is the only key R3 needs to store**: a record's scope is `team:<team id>` next to `group:<group id>` and the private `crewmate` scope. R3 adds no field to a team file or to `org.json`; a team deleted takes its records' readability with it (nobody reads as a member), and R3 decides whether to keep them. R5 may add an optional key `lead` to a team file (a crewmate id, validated on read like `reports_to`) and `capabilities` to the charter; both are additive. R6 writes through the same commands as the owner, so every proposal is checked by the rules above.

## Wire

All additive under `PROTO = 2`, behind the capability `crew_org` in `info.caps` of a crew server (`protocol.rs:112` is where `group_config` is pushed).

| Command | Phone scope | Reply |
|---|---|---|
| `team_create {group, name, mission?}` | `act` | the team |
| `team_update {id, name?, mission?}` | `act` | the team |
| `team_delete {id}` | `act` | `{}`; coded `crew.team.not_empty {id, members}` while it has members (rule 6 of crew-groups.md: no crewmate is left without the policy its team gave it) |
| `crewmate_org_set {id, team?, reports_to?, charter?}` | `act` | the crewmate as `crewmate_list` shows it |
| `group_update {id, mission?}` | `act` | the group (an existing command, one more optional argument) |

`crewmate_org_set` replaces only the keys it carries; `null` clears one (`present`, `protocol.rs:60`, the helper `crewmate_update`'s `setup_step` and `crew_policy_set`'s `egress` use). Reading is existing commands: `group_list` entries gain `mission` and `teams: [{id, name, mission, created_at, members: [crewmate id], policy: {rules, budget, error?}}]` (the `policy` summary has counts, not rules); `crewmate_list` entries gain `org: {team?, reports_to?, charter?}` only when the crewmate has any of it, so a server that never uses this sends what it always sent; `crew_policy_get` accepts `scope: "team"` with `id` = the team id (phone `read`, `crew_policy_set` stays off the phone) and, for `scope: "crewmate"`, gains `team: {id, name, rules, budget, error?}` (null when none): the team policy the crewmate's settings show. Codes: `crew.team.not_found {id}`, `crew.team.name_taken {name}`, `crew.team.not_empty`, `crew.org.forbidden`, `crew.org.no_group {id}`, `crew.org.cross_group {field, id}`, `crew.org.self`, `crew.org.cycle {chain}`, `crew.org.too_deep`; a bad name, length or glob is `hostd.invalid_argument`. Every change is audited: `team_created`, `team_updated`, `team_deleted` (crew-wide, with ids and names) and `config_changed {field: "org", from, to}` on the crewmate; a group's mission is `group_updated {field: "mission"}`. Pushes reuse `group_changed {group_id}` (team and mission changes) and `crewmate_updated` (a crewmate's place); both already have phone scope `read` (`crew/events.rs:80`). Each command has a phone scope in `required_scope` (`mobile/mod.rs:561-575`), an entry in `testdata/hostd/commands.json`, an entry in the client's command list (`client.rs:169-195`), and the shapes clients read are fixtures from the real serializer (`UPDATE_FIXTURES=1`).

**Export and import.** A group export carries `groups/<id>/teams/*.json` and each member's `org.json`; an archive that holds any is format 3 (older atlases refuse it with "update atlas", one without stays 1 or 2, as #804 did). Import with `--rename` gives the group, its teams and its crewmates new ids, so `org.json` is **remapped** (`team`, `reports_to`) with the same maps the import already keeps for crewmates and groups; a `reports_to` that names a crewmate outside the archive is dropped. A team policy file does not travel: policy is the new server's owner's to set, and importing rules from an archive would be a way to loosen a server (principle 6); the manifest names the teams that had a policy file (`teams_with_policy`) and the import report marks each of them `had_policy`, so `atlas hostd --crew-import` says which arrive without their rules. Keys of a team file, an `org.json` or a charter that this version does not know are dropped on import and on the wire (they are kept only when hostd rewrites its own files).

## The prompt

`task_prompt` (`runner/prompt.rs:330`) gets a block after the group's instructions and before the role, built when the task's prompt is built (a running task is never changed, as for #805). Hostd's own sentences; the owner's text (mission, team, charter) as written; **other crewmates' names only through `clean_name`** as quoted labels with their ids, since an agent can rename itself:

```text
You work in the group "Atlas" (mission: ...). Your team is "Reviewers" (mission: ...).
You report to "Build lead" (id k3j9x2). You manage "Reviewer 2" (id p8q1w5) and 3 more.
Your charter: mission ...; you own apps/mobile/**, docs/**; escalate: ...
```

A crewmate with no team, no manager, no reports, no charter, in a group with no mission, gets no block and a **byte-identical prompt**. The block says what the structure is; it grants nothing and the text says so in no way an agent could read as permission ("who to ask", never "you may"). Delegation prompts and cards are unchanged in R1.

## The org graph view

One component of data, two renderings (RFC 17.5: a visualization, not the model). The pure join lives in one module per client (`apps/desktop/src/lib/crew/org/orgGraph.ts`, `apps/mobile/lib/features/crew/org/org_graph.dart`) and is tested against the serializer's fixture; neither client hides a crewmate whose `group`, `team` or `reports_to` it cannot resolve: it lands in the unplaced list of its group.

- **Desktop** gets a fourth view next to chat, board and attention (`crewView.svelte.ts`, a named row of the Crew sidebar): **Organization**. One lane per group, naming its server and mission; inside it a box per team (name, mission, the team policy as "N rules" and its budget), the crewmates as cards placed by depth of `reports_to` (a layered tidy tree computed in `orgGraph.ts`, no layout dependency), solid edges for `reports_to`, dashed edges for delegations in flight (`run.parent` of a queued, running or held task, labelled with the task's title), crewmates of no team in an "unplaced" box, and the default group as one more lane. A card shows the face, name, role line, state (working, needs you, idle, paused, archived), the work now (the running task's title, else "N queued") and a badge when something needs the owner. A click opens the crewmate; a team box opens the team's editor. Keyboard: the cards are buttons in reading order (group, team, depth), arrows follow the edges, and a **list mode** toggle shows the same tree as an indented outline, which is also what a screen reader gets. A server without groups, teams or `reports_to` shows its crewmates as one lane with the way to start (new group, new team), never an empty canvas. The crewmate editor gains Team, Reports to and Charter; the group header's sheet gains Teams and Mission; the crewmate's settings show the **team policy** read-only (rule count, budget, a link to the team) next to the crewmate's own rows. Strings in en and pt-BR; no emoji.
- **Phone** gets an **Organization** page from the Crew tab: the same data as an outline, not a canvas (a pan and zoom graph on a phone is neither readable nor reachable by a screen reader): per group its mission, per team a section, inside it the members indented by `reports_to` with guide lines, each row the state chip and the work now, delegations in flight as a sub-line ("handing work to Reviewer 2: ..."), a tap opens the crewmate. It edits what `act` allows (teams, a crewmate's team, manager and charter); the team policy is read-only, as every policy is on the phone.
- Both gate on `crew_org` and keep working, unchanged, against a server that does not report it.

## Dependencies

- **#680 (F1)**: old clients must ignore `org` on a crewmate, `teams` and `mission` on a group and the `crew_policy_get` additions. All are optional keys.
- **#804 to #807, #685**: the layout, the lock, the directory, `group_of`, the archive.
- **#681 (A1)**: the policy files and `files_for`. **#694 (W2)**: lineage and the decision that `reports_to` is no delegation rule.
- Nothing in hostd's runtime: files, one more scope in an existing evaluator, one more block in an existing prompt.
- Built on this: R3 (scope key), R5 (`reports_to`, charter `owns`, the team), R6 (the commands), R2 (a goal's owner can be a team).

## Alternatives

- **An `organization.json` per server** (the issue's text): contradicts Q2's revision (several groups) and would put "the organization" above a unit the owner already named; a mission on the group says the same with no second file.
- **Teams as groups** (a group inside a group, or reusing `group.json` with a parent): a group carries repositories, slots, memory, secrets and a pause, none of which a team should; a nested group would make every #805 to #807 rule answer "which level".
- **Teams as one `teams.json` per group**: a rename rewrites every team and every team policy read lists through it; one file per team is crew-groups.md's argument for groups.
- **Team and manager inside `group.json` or `crewmate.json`**: rule 5 and the issue's own rule.
- **A member list in the team file**: two files to keep in step on every delete and move (rule 4).
- **Several teams per crewmate**: which charter, which prompt block, which R3 scope; A1's "most restrictive wins" would compose the policies, but nothing else composes. Overlap is `reports_to` plus delegation.
- **`reports_to` as a delegation allow** (and `team` selectors in delegation pairs): see decision 6; a selector like `team:<id>` in the crew file's pairs also makes that file unreadable to a hostd that does not know it, which would hold every call of the server on a rollback.
- **A team `delegation` or `egress` section**: egress is a per-Linux-user chain (A4), delegation is the owner's one file; both can be added later without changing this layout.
- **Owned paths as a hold rule**: needs negation in `Match`; advisory until R5 shows what routing needs.
- **A graph with a layout library or a force simulation**: a dependency and a moving picture for a tree of at most a few dozen nodes; the layered layout is deterministic and testable.

## Risks

- **A rolled-back hostd does not enforce a team policy.** It never reads `policy/teams/`, so a restriction that lives only there stops binding while it runs, and a client of that hostd sees no team at all. Teams, charters and `reports_to` themselves survive (acceptance 1); the rules do not bind. Mitigation: the docs say it, and a rule that must hold through a rollback belongs in the crew's, a project's or the crewmate's file, which every hostd of the line reads. `crew_policy_get` of a team says so in its reply text.
- **Stale references read as absent.** A deleted manager turns its reports into roots; a moved crewmate leaves its team. Correct and visible in the graph (the unplaced box), but silent: the audit keeps `crewmate_deleted` and `config_changed {field: "group"}`, and the graph's unplaced list is where the owner notices.
- **Cost on the call path.** `files_for` gains one `org.json` read and, only when it names a team, one team-file stat and one policy-file read per tool call, next to the three it already makes. Measured at implementation against the policy bench; if it shows, an in-memory index invalidated by the same changes is a local change inside `store/org.rs`.
- **The charter is text an agent trusts.** Owner-written, hostd-rendered, never from the repository or from another agent; names of others are quoted labels. A mission can still be a bad instruction; that is the owner's.
- **Importing an organization.** Remapping is the part most likely to drop an edge; the import test compares the graph before and after, with and without `--rename`.
- **A big team on a small screen.** The phone's outline collapses a team's subtree and shows counts; the desktop's list mode is the fallback.

## Acceptance

- **Survive a rollback.** Two groups with teams, charters and `reports_to` survive a hostd restart; a hostd that rewrites `crew.json` and `crewmate.json` the way a rolled-back one does, and deletes a crewmate, leaves the group files, teams, `org.json` files and team policies as they are, and the rest of the graph reads correctly (the deleted manager's reports are roots).
- **A team policy applies to every member.** A `deny` in the team's file ends a member's call under `bypass`, with `scope: "team"` in the card, the feedback and the audit; a member's call a rule of another team's file would deny runs; a member that leaves the team is no longer bound; a child delegated by a member is bound by the member's team rules (`scope: "parent"`) even when the recipient is in no team; the narrower budget of crew, team and crewmate stops the task; an unreadable team file holds the members' calls and nobody else's.
- **Shown in the crewmate's settings.** `crew_policy_get {scope: "crewmate"}` carries the team's rules and budget; the desktop settings and the phone profile show them, read-only.
- **Scenario H.** With the fixtures of two groups, one with two teams, a three-level `reports_to`, a running task, a held call and a delegation in flight, the desktop's organization view and the phone's page show organization, teams, agents, the work each does now and the delegation, in one view each, from the serializer's own payloads; in a UI instance of my own (never on the user's screen) the view is reachable by keyboard and its list mode matches the graph.
- **`reports_to` is no allow.** With a manager set and no delegation rule, a delegation to the manager is a held card; the explicit button writes a pair and the next one runs.
- **Prompt.** A crewmate with no org data gets a prompt byte-identical to before; one with it gets the block, with a renamed manager quoted through `clean_name`.
- **Export and import** keep teams, charters and edges with and without `--rename`, and carry no team policy.
- **Wire.** Every command has a phone scope, an entry in `testdata/hostd/commands.json` and the client list; the fixtures the clients read come from the real serializer; a desktop or phone build from before this change keeps showing the crewmates and groups (#680).
