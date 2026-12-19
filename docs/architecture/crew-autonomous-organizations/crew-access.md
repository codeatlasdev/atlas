# Crew access: your other computers and other people

Design note for one **Access** surface per crew server: who and what can reach a crew. The server block (version and update) and the devices list (phones and this computer) are built on what exists, in the same change as this note. This note designs the two pieces that change the trust model and are built after it: **another computer of yours** and **people**. Same fields as the other notes in this folder.

> **Superseded in part.** The data model, roles and wire of **People** are in [crew-members.md](crew-members.md) (#1254): `members/members.json`, `member_*` commands, roles decided by one command-to-ability table instead of bundles of phone scopes, and no terminal for a member. The Access screen, devices and invite flow below still describe the surfaces built on it.

## Decisions

- **One Access screen per crew server**, three blocks: Server (version, update, roll back), Devices (computers and phones in one list) and People (later). The desktop shows it in Settings → Atlas Crew → *server*; the phone shows the same lists read-only, with approve and unpair.
- **One way to establish trust, for every new device and every new person:** a QR or link, then a short phrase compared on both screens, then a tap on a device you already trust. Nothing joins a crew by knowing a link alone.
- **A computer of yours is the owner.** It reaches the server over SSH as the crew user, which can read the hostd token: owner-equivalent by construction. Approving one is adding its public key to the crew user's `authorized_keys`, done by hostd itself on the owner's approval, never by typing an address and a password on the new computer.
- **A person is never an SSH user.** SSH is owner-equivalent. People reach the crew through the relay as paired devices, with **roles that are named bundles of the phone scopes that exist** (`crates/atlas-host/src/mobile/mod.rs:52`), optionally limited to some groups.
- **The owner's credentials stay the owner's, and the invite says so.** A person's task runs with the crewmates' GitHub access; the pull request shows the crewmate's bot and the audit shows the person. This is the Coder lesson ([shared workspaces](https://coder.com/docs/workspaces/shared-workspaces)): say whose identity is used before anyone is invited.
- **`actor.id` becomes the person's id.** `crates/atlas-host/src/crew/actor.rs:5-6` already reserves this: "when hostd learns named users, `id` carries the name and nothing else changes". The owner stays `owner`.

## Exists

- Phone pairing: a one-time QR plus a 6-digit code, 2 minutes, five wrong tries cancel it; the new phone appears by itself; each phone has a name, scopes (`read`, `act`, `approve`, `term_read`, `term_write`), last seen, rename, activity and unpair (`docs/mobile.md`, `crates/atlas-host/src/mobile/mod.rs`).
- A paired phone's calls carry `device: "phone:<node>"` in the audit (`actor.rs`).
- The desktop's crew servers live in `~/.atlas/desktop/crew-servers.json`; a second computer joins today only by already having SSH access to the crew user (`crew_servers_add`), or by running the install again with a password.
- hostd authorizes the desktop by the socket (SSH-forwarded), phones by their paired node, Telegram by the one linked chat. There is no user directory.

## Missing

- A way for a second computer to join without SSH access set up by hand, approved from a device you trust.
- Any notion of a person other than the owner: invites, roles, removal, presence, and an audit that names who did what.
- One list of everything that reaches a crew, with one-tap removal, and an alert on your other devices when something new joins.

## Another computer of yours

**Flow.**

1. On the new computer, Atlas Crew → **Use a crew from another computer**. It makes an SSH key pair (or uses the one it has) and asks the relay for a request id; the screen shows a QR, the request's 6-digit code and a three-word phrase derived from the public key's hash (`amber-otter-lake`).
2. On a device you trust (a desktop that reaches the server, or the phone with Face ID first), **Add a device** → scan or type the code. hostd fetches the request from the relay, and the trusted device shows: "**Mac mini** wants to use **myserver**. Does it show *amber-otter-lake*?" with Deny and Allow.
3. On Allow, hostd appends the new public key to the crew user's `~/.ssh/authorized_keys` (one line, with a comment naming the device and the date), audits `device_added {kind: "computer", name, fingerprint}` with the approving actor, and answers the request through the relay with the server's address and port. The new computer adds the server to its registry and connects: "Connected now", no restart.
4. The request lives 10 minutes, is single-use, and five wrong codes cancel it, the pairing rules phones already follow.

**Remove.** The computer's row has Remove: hostd deletes its `authorized_keys` line by fingerprint and audits `device_removed`. **Sign out all other devices** removes every computer key but the approving one and every phone, after a confirm that warns when no other way in would be left.

**Wire (additive, behind the capability `device_access`):** `device_request_get {code}` (read on the trusted side), `device_approve {request, allow}` (owner only), `device_list {}` (computers from `authorized_keys` comments, phones from the mobile store), `device_remove {id}`. Phone scope: `read` for the list, `approve` for approving a device (the phone already confirms with Face ID).

## People

**Model.** `people.json` in the crew dir (0600): `{id, name, role, groups?, devices: [node ids], invited_by, created_at}`. A role is a bundle of scopes:

| Role | Can | Cannot | Scopes |
|---|---|---|---|
| Owner | everything, SSH, update, people | | all + SSH |
| Operator | send tasks, answer questions and cards, approve tool calls, watch terminals | type in terminals, see or set secrets, change crewmates, policy or people, update | `read`, `act`, `approve`, `term_read` |
| Viewer | see crewmates, tasks, audit and usage | anything that changes something | `read` |

A person's request is decided like a phone's today (`mobile::Scope` per command), then narrowed by `groups` when set (a crewmate outside them is not listed and not reachable). Owner-only commands (`crewmate_create`, `crew_policy_set`, `crewmate_secret_set`, `people_*`, updates) refuse every person with `crew.access.forbidden`.

**Invite.**

1. **Invite someone**: name, role, groups. hostd makes a single-use invite (7 days) and the desktop shows a link and a QR. The dialog says, before Send: "Ana's tasks run on your server with your crewmates' GitHub access. Pull requests show the crewmate's bot; the audit shows Ana."
2. Ana opens it in Atlas Mobile or Desktop. Her device pairs over the relay and waits. Every owner device gets a push, and her row says "**Ana** is waiting · Operator · iPhone 15 · *calm-river-fox*" with Approve and Deny.
3. Approved: "Ana joined as Operator." Her device's calls carry `actor: {kind: "person", id: "ana", device: "phone:<node>"}`.

Pending invites show a countdown with Resend and Cancel. A role change applies on the next request (no restart) with Undo for 10 seconds. Removing a person cuts her devices at once, with Undo for 30 seconds that restores the same devices; a lost device has no Undo.

**Wire (additive, behind `people`):** `people_list`, `people_invite {name, role, groups?}` → `{invite, link, expires_at}`, `people_invite_cancel`, `people_approve {person, device, allow}`, `people_set_role`, `people_remove`. All owner-only; `people_list` is `read` for an Operator (names and roles only, never devices of others).

## Risks

- **Locking yourself out.** Removing every computer key, or the last owner device, would leave the server reachable only from its console. Both removals refuse the last way in (`crew.access.last_way_in`).
- **A leaked invite.** It is single-use, expires, and is useless without the owner's approval and the phrase.
- **Misattribution.** Until GitHub actions carry the person, the audit is the source of truth for who asked; the invite says so.
- **Telegram stays the owner's.** A person does not get a Telegram channel in this design.

## Order

1. Server block and Devices list (built).
2. Another computer: relay request, `device_*` commands, `authorized_keys` handling with tests on a real crew server (scripts/crew-e2e.sh).
3. People: `people.json`, roles as scope bundles, invite and approve, `actor.id`.
