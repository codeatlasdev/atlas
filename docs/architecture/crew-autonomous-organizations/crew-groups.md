# Crew groups: several crews on one server

Design note for [#804](https://github.com/codeatlasdev/atlas/issues/804), the first piece of [#801](https://github.com/codeatlasdev/atlas/issues/801) in milestone `1.5.0-alpha.28` ([#808](https://github.com/codeatlasdev/atlas/issues/808)). It revises open question [Q2](open-questions.md) and gives R1 ([recommended-architecture.md](recommended-architecture.md)) a first, smaller step. Same seven fields as every recommendation in this folder.

## Decisions

- **Q2 is answered.** A crew server hosts **several groups**. A group lives on **one** server and never spans two. A crewmate is in **one** group. A crewmate that names none is in the **implicit default group**, which has no file and no id, so a server that never creates a group behaves exactly as it does today.
- **Teams (#698) are built inside a group** ([organization.md](organization.md)). A team is a subset of one group's crewmates with a charter; it never crosses groups. This follows [Grand Line, Q1](https://github.com/codeatlasdev/atlas/discussions/343): "a squad stays per project".
- **The user-facing word is group** (pt-BR: **grupo**). Decided by the maintainer on 2026-11-30, checked against `i18n/style/README.md`: rule 4 says one noun per concept in every surface and both languages, and "crew" already names two things there (the Crew feature, and the whole server's team in `i18n/glossary.yaml`). "Organization" is the RFC's word for the entity above teams (R1) and would claim a meaning this note does not give it; a group is smaller than the RFC's organization and larger than a team. The glossary gets `group` / `grupo`; the code uses `group` too (`group_create`, `groups/<id>.json`).
- **Across servers nothing is shared.** The desktop and the phone list the groups of every server in `crew-servers.json` next to each other and name the server as a property of each group. hostd still never talks to another hostd.

## Exists

- One unit of configuration, the server: `crew.json` (`max_agents`, `agent_memory_max`, `default_approval`, `allow_bypass`, pause, `public_url`) and the GitHub login. `crates/atlas-host/src/crew/store/mod.rs`, `CrewSettings`.
- A crewmate is `crew/<id>/crewmate.json` plus files beside it (`memory.md`, `tasks.jsonl`, `secrets.json`, ...). `store::archive::export` takes a list of crewmate ids and moves them to another server.
- Q2 recommended "one server is one organization until a real need for more appears", and R1 inherited it (`organization.json` in the crew dir, one per server).
- The desktop keeps a flat list of crew servers (`crew-servers.json`); nothing says which crewmates belong together.

## Missing

- An entity that says "these crewmates are project A, those are project B" on one server, with a name and the repositories of the project.
- A place for what a group owns later: instructions (#805), secrets (#805), repository bounds (#806), slots and memory caps (#807), a status (#685). Without a layout agreed now, each of those would invent its own file and its own rules for who writes it.
- Commands to list, create, rename, delete a group and to move a crewmate into or out of one; a push event for clients; an export and import that carry a group with its members.
- A listing in the desktop and the phone that groups crewmates across servers.

## Why

[#801](https://github.com/codeatlasdev/atlas/issues/801) measured it on one server (12 vCPU, 23 GiB, 6 crewmates of one repository): a second project would share the agent slots, the memory cap, the GitHub identity and the kill switch with the first, and the shared rules are copied into every role. Q2's condition ("a real need for more appears") is met. The need is per project, not per server, so the unit is a group inside the server, and the server stays the unit of hardware, isolation and sign-in.

## Dependencies

- **#680 (F1)**: old desktop and phone builds read `crewmate_list`, which gains an optional `group` key, and `group_changed` reaches them. They must ignore both; #680 makes them tolerant of unknown fields and values. The group commands are called only by a client that saw the `crew_groups` capability.
- Nothing in hostd: groups are files. No new process, no database.
- Built on top of this note: #805, #806, #807 and #685 (the group part). #698 later.

## On-disk layout

Everything below `<crew dir>`, the hostd directory that holds `crew.json` and `crew/`.

```text
<crew dir>/
  crew.json                         unchanged
  crew/<crewmate id>/
    crewmate.json                   unchanged: no group field, ever
    group.json                      {"group": "<group id>"}; absent = default group        (#804)
    status.json                     per-crewmate status                                    (#685)
    limits.json                     memory_max, concurrency                                (#807, #802)
  groups/
    <group id>.json                 the group file                                         (#804)
    <group id>/                     what a group owns that is not a few small keys
      instructions.md               prepended to every member's role                       (#805)
      secrets.json                  0600, never returned in a reply                        (#805)
      status.json                   active | paused                                        (#685)
```

The **group file** is one JSON object, owner-only (0600), written atomically by hostd, which is its only writer:

| Key | Type | Owner | Meaning |
|---|---|---|---|
| `id` | string | #804 | Random 128-bit id like a crewmate's, the file's name without `.json`. Never reused, never changes |
| `name` | string | #804 | 1 to 40 characters once trimmed, unique on the server (case-insensitive) |
| `projects` | array of string | #804 stores, #806 enforces | Normalized repository URLs (below). Empty: no bound |
| `created_at` | number | #804 | Unix seconds |
| `max_agents` | number, optional | #807 | Agents of this group at once |
| `agent_memory_max` | number, optional | #807 | Bytes one agent of this group may use |

Rules that make the later items additive:

1. **A key is added, never renamed or retyped**, and an absent optional key means "inherit from the server". #805, #806 and #807 add optional keys or files; none changes #804's.
2. **Unknown keys survive a rewrite.** The group file's reader keeps keys it does not know and writes them back, so an older hostd of the same line that edits a group (a rename) does not drop what a newer one stored.
3. **Text, secrets and state get their own files** under `groups/<id>/`, each with its own writer and its own mode, so a status write cannot race a rename and a secret is never in the file `group_list` reads.
4. **Membership is on the crewmate's side** (`crew/<id>/group.json`), not a member list in the group file. Deleting a crewmate (its directory goes) and moving it are one-file operations that cannot leave a group naming a crewmate that no longer exists. The members of a group are found by reading the membership files; a membership naming a group that has no file reads as the default group.
5. **A group is never a field of `crew.json` or `crewmate.json`.** A rolled-back hostd rewrites those two and drops fields it does not know; it knows nothing of `groups/` or `group.json`, so it leaves them as they are.
6. **Delete is refused while the group has members** (`crew.group.not_empty`), so no crewmate is ever left without the rules, secrets and bounds its group gave it.

**Projects** are normalized by the one function `normalize_public_url` already uses for `public_url`: `https` only, a host, no user, password, query or fragment, no trailing slash; the repository form also drops a trailing `.git`. #806 compares every GitHub event and every project of a member against this form, so a URL is compared as a string.

## Wire

All additive under `PROTO = 2`, behind the capability `crew_groups` in `info.caps` of a crew server.

| Command | Phone scope | Reply |
|---|---|---|
| `group_list {}` | `read` | `{groups: [{id, name, projects, created_at, members: [crewmate id]}]}` |
| `group_create {name, projects?}` | `act` | the group |
| `group_update {id, name?, projects?}` | `act` | the group |
| `group_delete {id}` | `act` | `{}`; coded `crew.group.not_empty {id, members}` while it has members |
| `crewmate_set_group {id, group?}` | `act` | the crewmate as `crewmate_list` shows it; `group` absent or `null` puts it back in the default group |

`crewmate_list` entries carry `group: "<id>"` only for a member of an existing group. The push event is `{"ev":"group_changed","group_id":...}` (scope `read` for a phone), sent for every create, update, delete and membership change (a membership change also sends `crewmate_updated`). Other codes: `crew.group.not_found {id}`, `crew.group.name_taken {name}`; a bad name or URL is `hostd.invalid_argument`. Every change is audited: `group_created`, `group_updated`, `group_deleted` in the crew-wide log and a `config_changed {field: "group"}` line on the crewmate.

**Export and import.** `store::archive` writes `groups/<id>.json` and each member's `group.json` for a group export (`--group <id>`) and for a whole-server export; an export of chosen crewmates carries no group. An archive with a group is format 2 (an older atlas refuses it with "update atlas"; one without a group stays format 1 and imports anywhere). Secrets travel only with `--with-secrets`, as for crewmates. Import recreates the group; a group id or name already on the server is refused, and with `--rename` the group gets a new id and, if its name is taken, the name `<name> (2)`, like crewmates get new ids.

## Alternatives

- **Fields in `crew.json` or `crewmate.json`** (a `groups` list, a `group` on the crewmate): the issue's rule forbids it, and a rolled-back hostd would drop them on its next write, leaving members without a group.
- **A member list inside the group file**: two files to keep in step on every delete and move, and a crash between them leaves a dangling id.
- **One `groups.json` for every group**: a rename of one group rewrites the others; #805 to #807 would all write the same file.
- **The word "organization" or "crew"**: see Decisions.
- **A group that spans servers**: needs hostd to talk to hostd (Q2's old reason). The listing across servers gives the view without the machinery.
- **Several groups per crewmate**: a crewmate has one workdir, one set of secrets and one pause state; "which group's limits apply" has no good answer. Overlap is `reports_to` and delegation rules, not several teams: a crewmate is in at most one team ([organization.md](organization.md)).

## Risks

- **A new field every client lists.** `crewmate_list` gains `group`; a client from before #680 that decodes strictly would drop the crewmate. Mitigation: #680 first, and the field is optional.
- **A group file edited by hand to a bad shape.** The listing skips an unreadable group file and says so in hostd's log, like an unreadable crewmate; its members read as the default group until it is fixed.
- **Two groups with the same name** after an import: refused or renamed, as above.
- **Rollback.** A rolled-back hostd does not list groups and does not delete their files; the crewmates it lists are the same. Rolling forward again lists the same groups with the same members. If the rolled-back hostd deletes a crewmate, its directory (and so its membership) goes with it, which is the correct result.
- **Move between groups while a task runs.** Membership only decides which group's rules apply to the next task; #805 to #807 read it at task start, so a running task is not changed.

## Acceptance

- Two groups created on one server with members; both survive a hostd restart; a hostd that rewrites `crewmate.json` and `crew.json` the way a rolled-back one does leaves the group files, the membership files and every member intact.
- A group exported from server A and imported on server B has the same members and the same group, and no secret unless the export asked for secrets.
- The desktop with two crew servers lists crewmates by group, each group naming its server; a server with no groups looks as before.
- A desktop or phone build from before this change keeps showing the crewmates (#680).
- Every command has a phone scope and an entry in `testdata/hostd/commands.json`; the fixtures the clients read come from the real serializer.
