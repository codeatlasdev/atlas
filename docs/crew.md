---
title: "Atlas Crew"
description: "Run named AI agents (crewmates) 24/7 on your own Linux server, driven from Atlas Desktop, Atlas Mobile, Telegram or a webhook."
---

# Atlas Crew

Atlas Crew runs AI agents around the clock on a Linux server you own, without your laptop. You install `atlas hostd` as a systemd service on the server (a **crew server**); on it you recruit **crewmates**: named agents with a role, a look, a task queue, memory and automations. Agents (omp, Claude Code, Codex, OpenCode) run on your own subscription or API key; Atlas Crew never calls a model API.

| Word | Meaning |
|---|---|
| **crew** | everything you run with Atlas Crew; crew-level settings |
| **crew server** | a Linux machine that runs crewmates (`atlas crew install`) |
| **crewmate** | one agent with a name, role, agent engine, approval mode, look, memory and tasks |
| **task** | one prompt a crewmate works on, one at a time per crewmate |
| **automation** | something that starts a task by itself: a schedule, an interval, a webhook, a GitHub event, a file change, another crewmate or a service (`triggers` on the wire) |

Sections: [Install a crew server](#install-a-crew-server) · [Back up and move crewmates](#back-up-and-move-crewmates) · [Sign agents in](#sign-agents-in) · [Crewmates](#crewmates) · [Tasks and approvals](#tasks-and-approvals) · [Automations](#automations) · [GitHub](#github) · [Telegram](#telegram) · [Dictation](#dictation) · [Spoken replies and voice answers](#spoken-replies-and-voice-answers) · [Push notifications](#push-notifications) · [Notification policy](#notification-policy) · [Desktop](#atlas-desktop) · [Mobile](#atlas-mobile) · [MCP tools](#mcp-tools-for-the-agent) · [Security model](#security-model) · [Troubleshooting](#troubleshooting) · [Crewmate look](#crewmate-look) · [End-to-end test](#end-to-end-test-on-real-systemd) · [Code map](#code-map) · [Reference](#reference)

## Install a crew server

```sh
# 1. One time, needs sudo on the server
atlas crew install ubuntu@myserver.example.com

# 2. Sign each agent in as the crew user (see below)
atlas crew login ubuntu@myserver.example.com claude

# 3. Add the server in Atlas Desktop (Atlas Crew → Settings), or reach it from Atlas Mobile through a computer you paired
```

Requirements:

- A Linux server, x86_64 or aarch64 (arm64: Graviton, Oracle A1, Hetzner CAX), with `systemd` and `sudo` (passwordless sudo when you run the command from a terminal). Any other architecture is refused with a message saying so.
- An SSH public key on your machine: the one `ssh` itself would offer for that host (`ssh -G` lists the `IdentityFile`s of `~/.ssh/config` and the default names; a key with any name works). It is looked up before anything on the server changes.
- Internet access on the server **or** on your machine (the release is then downloaded here and sent over ssh), or a Linux `atlas` of the server's architecture (see [Offline install](#offline-install)).

`atlas crew install <ssh-target>` does, in order: one preflight probe that changes nothing and names **every** missing piece at once (systemd running as PID 1, sudo, curl, tar, git, sha256sum, awk, useradd, ... each with the package that has it); stages `atlas` as `/usr/local/lib/atlas-crew/atlas.new`; creates the `atlas-crew` system user (home `/var/lib/atlas-crew`); links the binary at `<home>/.atlas/bin/atlas`; writes and enables `/etc/systemd/system/atlas-crew.service` (every unit the install owns, that one and the helper units, is first **unmasked** if it was masked, with a step line saying so, and written to a temp file that is moved over the path, so a symlink at the path, a mask included, is replaced and never written through; if the unmask is refused the install stops and prints the `sudo systemctl unmask <unit>` to run on the server); swaps the binary in (a binary that was already there stays as `atlas.prev`), starts the service and **waits up to 60 s for hostd to answer**, rolling back to `atlas.prev` when it does not (a dead binary fails the install and points at `atlas crew logs`, it is never reported as ready); appends your SSH public key to the crew user's `authorized_keys`. The service starts on boot and restarts on failure.

### Add a crew server in Atlas Desktop

Atlas Desktop does the same on macOS, Linux and Windows, from one form (address and port, or a server picked from `~/.ssh/config`) with the sign-in method chosen up front:

- **SSH key** (the default when this computer has one). The form shows the key `ssh` will use for that address (`ssh -G`: a `~/.ssh/config` alias has its own) and **Choose another…** opens a file picker for any private key; picking `id_work.pub` means `id_work`. The key is passed as `-i … -o IdentitiesOnly=yes` to every ssh call of the install (`atlas crew install --identity <key>`, also on `atlas crew browsers install|status`), and it is kept in `crew-servers.json` (`identity`, a path, never the key) so the tunnel, the mobile relay and Settings use the same one after a restart. A key without its `.pub` works: the public key is derived from it (`ssh-keygen -y`).
- **Password.** The account password signs in once, Atlas adds this computer's public key to the server's `authorized_keys` (a key is created first when there is none; adding twice does not stack copies) and then installs with the key, so later connections need no password. The password is never on a command line, in the environment or on disk: `ssh` runs Atlas Desktop's own executable as its `SSH_ASKPASS` program (`SSH_ASKPASS_REQUIRE=force`), and that process fetches the password from a one-shot local endpoint (a Unix socket in a private directory, a named pipe on Windows) that exists only for that ssh call and serves a few connections at most. It answers only a password prompt, never a passphrase or host-key question. A `.sh` or `.cmd` helper was rejected: it would hold the password in a file and cannot be one program on every OS.

Before anything is installed the form makes one connection (`first contact`) and trusts a host key this computer has never seen, like `StrictHostKeyChecking=accept-new`; a key that **changed** is refused with the command that forgets the old one. Every failure says what it is and what to do: a refused key names the key and offers the password or another key; a server that is down, silent or misspelled says so; a server that takes only keys sends you back to the key; sudo that wants a password asks for it; a masked unit shows the `hint:` line the CLI printed (`atlas crew install` writes `hint: …` on stderr when it knows the fix). The tool's own last line stays under **Details**.

On Windows, `ssh` and `ssh-keygen` come from the optional **OpenSSH Client** feature (Settings → System → Optional features → Add a feature, or `Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0` in an administrator PowerShell). Without it the form says so, with the command, instead of failing later.

### On a server that already runs crewmates

Servers installed before the rename used the name `atlas-bot`. Nothing breaks and nothing is lost:

- `atlas bot …` still works as an alias of `atlas crew …` (hidden from `--help`), so existing scripts keep running.
- Run `atlas crew install <ssh-target>` again on that server. It stops, disables and removes the old `atlas-bot.service`, removes `/usr/local/lib/atlas-bot/`, installs `atlas-crew.service` and **keeps your data**.
- If the system user `atlas-bot` exists it is **reused**, never renamed or deleted: its home (`/var/lib/atlas-bot`) holds your crewmates, memory and secrets. The installer says so and prints a `user: <name>` line. New servers get `atlas-crew`.
- On the first start, hostd renames the store `<hostd dir>/bots/` to `<hostd dir>/crew/` (and Atlas Desktop renames `~/.atlas/desktop/bot-hosts.json` to `crew-servers.json`). If both old and new exist, the new one wins and the old one is left untouched with a log line.

Run `atlas crew status <ssh-target>` afterwards to check.

### Commands

| Command | What it does |
|---|---|
| `atlas crew install <ssh-target> [--yes] [--port N] [--identity KEY] [--binary PATH] [--browsers] [--voice] [--voice-model small\|base]` | install or migrate a crew server (above), x86_64 or aarch64. `--port` for a non-standard SSH port; `--identity` signs in with that private key (`ssh -i`) and installs its public key for the crew user; `--binary` uploads that Linux `atlas` (the server's architecture) instead of downloading this version's release (also read from `ATLAS_CREW_BINARY`); `--browsers` also installs the capture browsers ([Captures](#captures)) |
| `atlas crew update <ssh-target> [--version X] [--rollback] [--port N] [--binary PATH]` | put a release (default: this CLI's version) on a crew server, keep the old binary as `atlas.prev`, restart, wait for hostd, roll back by itself when it does not come back; `--rollback` restores `atlas.prev` ([Update a crew server](#update-a-crew-server)) |
| `atlas crew uninstall <ssh-target> [--yes] [--port N]` | lists what it will delete (the crew home, the number of crewmates and its size), stops and removes the service, the crew user (and its home, so your crewmates) and `/usr/local/lib/atlas-crew`. In a terminal it offers an export first and asks you to type the server name; `--yes` skips the questions but still prints what was deleted and that it is gone; with neither a terminal nor `--yes` it refuses. Refuses while the user still has a login session; it never kills processes |
| `atlas crew export <ssh-target> [-o FILE] [--crewmate ID]… [--with-secrets] [--port N]` | writes one archive of the crewmates ([Back up and move crewmates](#back-up-and-move-crewmates)) |
| `atlas crew import <ssh-target> <FILE> [--rename] [--port N]` | restores an archive into a server |
| `atlas crew status <ssh-target> [--port N] [--json]` | `systemctl status` of the service plus `atlas hostd --status` as the crew user, then one line with the server's atlas version: up to date, **behind** this CLI (run `atlas crew update`), ahead, or unknown; then a line per root helper (`atlas-crew-spawn`, `atlas-crew-provision`) that is **older than hostd**, with `atlas crew install <ssh-target>` to fix it. `--json` prints one object: `service`, `hostd`, `atlas {server, cli, freshness}`, `helpers [{name, unit, reachable, version, state}]` and `fix` (the commands, empty when nothing is behind) |
| `atlas crew pause <ssh-target> [--port N]` | the kill switch: cancels every running task, holds the queues, skips automations. Runs `atlas hostd --crew-pause` on the server as the crew user ([Pause and resume](#pause-and-resume)) |
| `atlas crew resume <ssh-target> [--port N]` | starts the queues again (`atlas hostd --crew-resume`) |
| `atlas crew logs <ssh-target> [-f] [--port N]` | last 200 lines of `journalctl -u atlas-crew`; `-f` follows |
| `atlas crew login <ssh-target> <agent> [--port N]` | opens `ssh -t <crew-user>@<host> <agent-binary>` (with the same `PATH` the Desktop's engine check uses: `~/.local/bin`, `~/.bun/bin`, `~/.npm-global/bin`, so an agent installed there is found) so you finish the agent's own sign-in. `<agent>` is `omp`, `claude`, `codex` or `opencode`; the command prints the install line for that agent first |
| `atlas crew pair <ssh-target> [--port N]` | pairs a phone with this crew server directly, from any machine that can SSH to it: prints a QR code, a 6-digit code and the link (`atlas hostd --mobile-pair` as the crew user; one code, 120 s). The phone keeps the server in its computers, so the crew works with your own computer off ([Atlas Mobile](mobile.md#pair-a-crew-server-with-no-computer-in-the-loop)) |
| `atlas crew browsers install <ssh-target> [--port N] [--identity KEY]` | installs Playwright's chromium and webkit for the `capture` tool ([Captures](#captures)); idempotent. Nothing from npm runs as root: sudo is used only for one `apt-get install` that atlas builds itself |
| `atlas crew browsers status <ssh-target> [--port N] [--identity KEY]` | one line per missing piece (node older than 20 or missing, npm, runner, Playwright package or version, each browser, a browser that cannot start for lack of libraries); says it is ready and exits 0 when nothing is missing, exits 1 otherwise |
| `atlas crew voice install <ssh-target> [--model small\|base] [--port N] [--identity KEY]` | builds the pinned whisper.cpp and fetches its model for [dictation](#dictation); idempotent. Every download is checked against a pinned sha256 before it is used; sudo is used only for one `apt-get install` of cmake, a C++ compiler, make and ffmpeg, when missing. `atlas crew install --voice` does the same |
| `atlas crew voice status <ssh-target> [--port N] [--identity KEY]` | one line per missing piece (binary, its version, no model, ffmpeg, a binary that does not start); says it is ready and exits 0 when nothing is missing |
| `atlas crew toolchain sync <ssh-target> [PROJECT] [--channel C] [--component X]… [--target T]… [--dry-run] [--json] [--port N] [--identity KEY]` | installs the Rust toolchain a project pins into the server's one shared `RUSTUP_HOME`, once for every crewmate ([Toolchains for crewmates](#toolchains-for-crewmates)). `PROJECT` is a folder with a `rust-toolchain.toml` (default: the current one); `--channel`, `--component` and `--target` name the toolchain instead, which is what a parked task prints. Only what the home lacks is installed; `--dry-run` says what that is and changes nothing; `--json` prints the pin, what was missing and what ran. sudo only creates the folder; the install runs as the crew user and ends in the crew audit (`toolchain_synced`) |
| `atlas crew toolchain status <ssh-target> [PROJECT] [--channel C]… [--json] [--port N] [--identity KEY]` | the toolchains in the shared home, a home a crewmate could write to, and (with a pin) what it still lacks and the command that fixes it; exits 1 when the pin is not met or the home is writable |

### One SSH path

Every ssh call to a crew server (every `atlas crew` command, Atlas Desktop's engine check, agent install and sign-in terminal, the hostd tunnel and the relay Atlas Mobile uses) is built by one helper, `atlas_core::ssh::SshTarget`, from the server's address and port. A non-22 port is given once: `--port N` on any `atlas crew` command, or at install in Atlas Desktop, which keeps it with the server in `~/.atlas/desktop/crew-servers.json` (`"port": 2222`; no `port` means 22, and a port set in `~/.ssh/config` still applies to a server added before the field existed). The agents' dirs (`~/.local/bin`, `~/.bun/bin`, `~/.opencode/bin`, `~/.npm-global/bin`) are put on the remote `PATH` for the check, the install, `atlas crew login` and the sign-in terminal, so an agent installed by its own installer is found in a non-interactive ssh command.

Windows clients: OpenSSH for Windows has no connection sharing, so `ControlMaster`/`ControlPath`/`ControlPersist` are only passed on macOS and Linux (every call there is its own handshake); a remote script is sent with no double quote in the command line, which Windows' argument parsing would mangle. The SSH key onboarding looks for is the one `ssh -G` lists for the host (`~/.ssh/config` `IdentityFile`s and the default names), not only `id_ed25519` and `id_rsa`.

### Offline install

If the server cannot download the release (no internet, or behind a proxy it has no settings for), `atlas crew install` and `atlas crew update` download it **on your machine** (with your `https_proxy` and curl settings), check its `.sha256`, and send the binary over ssh. Only if that fails too does it use a Linux `atlas` you put at `~/.atlas/remote/atlas-x86_64-linux` (x86_64) or `~/.atlas/remote/atlas-aarch64-linux` (arm64); `--binary` always wins. The downloaded release is checked against its `.sha256` before it is installed.

## Update a crew server

```sh
atlas crew update ubuntu@myserver.example.com                 # to this CLI's version
atlas crew update ubuntu@myserver.example.com --version 1.6.0 # to a specific release
atlas crew update ubuntu@myserver.example.com --rollback      # back to the binary before the last update
```

`atlas crew status <ssh-target>` ends with the server's atlas version and says when it is **behind** this CLI (or ahead of it, or unknown because hostd is not running). That is the cue to update.

`atlas crew update` needs the server already installed (`atlas crew install`), passwordless sudo and the same Linux x86_64 or aarch64 host as install. In order, on the server:

1. Downloads the release asset for the server's architecture (`atlas-<version>-x86_64-unknown-linux-gnu.tar.gz` or `…-aarch64-unknown-linux-gnu.tar.gz`), checks its `.sha256` and stages it as `/usr/local/lib/atlas-crew/atlas.new`. With no internet on the server it uploads the [offline](#offline-install) binary instead; `--binary PATH` uploads that file (no version check then: any hostd that answers is accepted).
2. Copies the running `atlas` to `atlas.prev`, moves `atlas.new` over `atlas` and restarts `atlas-crew.service`.
3. Waits up to 60 s for `atlas hostd --status` to answer as the crew user.
4. If hostd does not answer, **restores `atlas.prev` and restarts again by itself**, then exits with an error saying it rolled back (exit code of the command is non-zero). If even the old binary does not come up it says so and points at `atlas crew logs`.

**What a rollback does not carry.** An older hostd ignores the files it does not know and leaves them as they are: groups, teams, a crewmate's place and a team's policy come back untouched when you update again. What it does not do is enforce them: a team's rules do not bind on an older hostd, so put rules that must survive a rollback at crew, project or crewmate scope ([Organization](#organization-teams-charters-and-reports-to)).

`--rollback` does steps 2 and 3 with `atlas.prev` explicitly; the binary it replaces becomes the new `atlas.prev`, so running it twice goes back to where you were. It fails with a clear message when there is no `atlas.prev`.

5. **Refreshes the capture runner**, after the new hostd is up, on a server that already has the [capture browsers](#captures) (`/usr/local/lib/atlas-crew/capture/runner.mjs` exists): `runner.mjs` and `detectors.mjs` are rewritten as the crew user, the same way `atlas crew browsers install` writes them. No root, no npm, no browser download; the package and its lock are not touched (they move with `atlas crew browsers install`, which `atlas crew browsers status` asks for when the pinned Playwright differs). A server without the capture runtime is left alone (one that still has it in the crew home, from before [#693](https://github.com/codeatlasdev/atlas/issues/693), gets it moved by `atlas crew browsers install`), and `--rollback` keeps the runner it has. Without this step a new hostd would ask an old runner for the [UI detectors](#ui-detectors-temporary), get no findings and fail every UI gate scenario; if that ever happens the error says `this server's capture runner predates the UI detectors` and names the fix (`atlas crew update` or `atlas crew browsers install`).

Only `/usr/local/lib/atlas-crew/` changes, plus the two capture runner files above when they exist. The crew home (crewmates, memory, secrets, `crew.json`) is never touched, and the update never calls pause or resume: the paused flag lives in `crew.json` and hostd reads it again on start, so **a paused crew stays paused**. The restart is a daemon restart: a task that was running is put back at the head of its queue and run again, marked `resumed` (after 2 restarts it fails instead), and queued tasks are picked up again when hostd is back ([What survives a restart](#what-survives-a-restart)). Pause the crew first (`atlas crew pause`) if you do not want a task cut in the middle and run again.

### arm64 servers

Graviton, Oracle Ampere A1 and Hetzner CAX servers work the same way: `atlas crew install` and `atlas crew update` read `uname -m` on the server (`x86_64` or `aarch64`/`arm64`) and download the matching asset. Any other architecture is refused before anything changes. The aarch64 build is the CLI only (it is what a crew server runs); it is built on Ubuntu 22.04, so it runs on glibc 2.35 or newer (Ubuntu 22.04, Debian 12).

## Back up and move crewmates

```sh
atlas crew export ubuntu@myserver.example.com                      # atlas-crew-myserver.example.com-<date>.tar.gz here
atlas crew export ubuntu@myserver.example.com -o aria.tar.gz --crewmate <id> --with-secrets
atlas crew export ubuntu@myserver.example.com -o alpha.tar.gz --group <group id>   # a crew group and its members
atlas crew import ubuntu@newserver.example.com aria.tar.gz [--rename]
```

`export` runs `atlas hostd --crew-export` on the server as the crew user and streams one `.tar.gz` back over SSH. It reads the files directly, so it works with the service stopped, and it never overwrites a local file (`-o` names another). The command reads the archive back and lists the crewmates in it. A server whose `atlas` predates this feature says so; run `atlas crew install <ssh-target>` to update it.

| In the archive | Notes |
|---|---|
| `manifest.json` (always first) | `format` (`1`; `2` when it carries a crew group; `3` when it carries a team or a crewmate's `org.json`), `atlas_version`, `created_at`, whether it has secrets, the crewmates' ids and names, and `groups` (id and name) |
| `groups/<id>.json` | a crew group's file (format 2 only): name, repositories and every key a later version added |
| `groups/<id>/instructions.md`, `defaults.json` | what the group carries for its members; `groups/<id>/secrets.json` only with `--with-secrets` |
| `groups/<id>/teams/<team>.json` | a team of an exported group (format 3 only); its policy file is not carried, and the manifest names the teams that had one |
| `crew/<id>/group.json` | the membership of a member of an exported group |
| `crew/<id>/org.json` | a member's team, `reports_to` and charter (format 3 only) |
| `crew.json` | the crew-wide settings; `paused` is never carried |
| `crew/<id>/crewmate.json` | definition and automations, written in the current shape (a server installed as Atlas Bot exports in the new names) |
| `crew/<id>/memory.md`, `tasks.jsonl`, `usage.jsonl`, `usage-<date>.jsonl.gz` | memory, task history, usage (the live file and its rotated history) |
| `crew/<id>/secrets.json` | **only with `--with-secrets`** |

- **Secrets are opt-in.** Without `--with-secrets` the archive has no `secrets.json`, and a webhook automation (whose token is a credential) arrives with its token cleared and **disabled**; create a new webhook after the import. With `--with-secrets` the file holds credentials in clear text: it is written with mode 0600 and the command says so. Guard it and delete it when done.
- **Never exported:** the `work/` checkout, the saved agent session (`session.json`), the GitHub "already seen" files, and the agents' sign-in files (they live outside the crew data). After an import, run `atlas crew login <ssh-target> <agent>` on the new server.
- **Across servers.** The archive is plain `tar.gz` of text, so it moves between x86_64 and arm64 servers and between Atlas versions that read the same `format`.

`import` checks the manifest on your machine first, then sends the file; the server writes nothing until every check has passed.

- **Unknown format.** An archive with a `format` this version does not read is refused whole ("update atlas").
- **Id collisions.** A crewmate id that already exists on the server is refused, and nothing is imported. `--rename` gives colliding crewmates new ids; an after-crewmate automation that followed one of them follows its new id. Imported automations start fresh (`last_fired` cleared).
- **Groups.** `export --group <id>` (repeat for several) writes the group and its members; a whole-server export writes every group; `--crewmate` alone writes no group, so those crewmates arrive in the default group. An archive with a group is format 2: an older Atlas refuses it ("update atlas") instead of dropping the group. Import recreates the group with its members. A group id or name (compared without case) already on the server refuses the import, and `--rename` gives the group a new id when the id is taken and the name `<name> (2)` when the name is taken (only what clashes changes). A group file carries no secret; its secrets travel only with `--with-secrets`.
- **Settings.** `crew.json` is restored only on a server that has none: a running crew keeps its own settings and its pause state.
- **Safe paths.** An entry that is not `manifest.json`, `crew.json`, `groups/<id>.json`, `groups/<id>/<instructions.md, defaults.json or secrets.json>` or `crew/<id>/<one of the files above>` (a `..`, an absolute path, nesting) refuses the whole archive.

## Sign agents in

Agents are installed and signed in as the crew user. `atlas crew login <ssh-target> <agent>` prints the official install line and opens the sign-in session:

| Agent | Install line (run as the crew user) |
|---|---|
| omp | `curl -fsSL https://omp.sh/install \| sh` |
| Claude Code | `curl -fsSL https://claude.ai/install.sh \| bash` |
| Codex | `npm_config_prefix="$HOME/.npm-global" npm install -g @openai/codex` |
| OpenCode | `curl -fsSL https://opencode.ai/install \| bash` |

The unit's `PATH` already includes `~/.atlas/bin`, `~/.bun/bin`, `~/.local/bin`, `~/.opencode/bin` and `~/.npm-global/bin`. A crewmate can also use a custom provider (your own gateway) set in its settings; keys go to its `secrets.json` ([Security model](#security-model)).

### Signing in from the phone

With no PC on, a phone paired to the crew server signs an engine in itself (Crew settings → **Engine sign-in**, or **Sign in here** on a "Sign in to …" card). `crew_engine_login {engine}` opens a terminal as the crew user that runs only that engine's login command, and `crew_engine_status {refresh?}` says per engine `signed_in`, `needs_signin`, `not_installed` or `unknown`:

| Engine | Login terminal | Status check (run as the crew user) | An expired sign-in shows up as |
|---|---|---|---|
| Claude Code | `claude auth login` | `claude auth status` (exit 1 = signed out) | `Please run /login`, `Not logged in`, `Login expired`, `OAuth token has expired`, `Invalid API key` |
| Codex | `codex login --device-auth` (a code to enter on the phone: the server has no browser) | `codex login status` (exit 1, `Not logged in`) | `Please log out and sign in again` (refresh token expired, reused or revoked) |
| omp | `omp login` (provider picker) | `omp auth export` (credential rows) | `No API key for provider: …` |
| OpenCode | `opencode auth login` | `opencode auth list` | `ProviderAuthError`, `Unauthorized` |

Sources: the CLIs' own docs and source (`code.claude.com/docs/en/cli-reference` and `/errors`, `openai/codex` `codex-rs/cli` and `codex-rs/login`, `omp.sh/docs` and `oh-my-pi` `docs/providers.md`, `opencode.ai/docs/cli/providers`). The table is `crew/engine_login.rs` (`ENGINES`), the only list of what a phone may start: any other name is refused (`unknown engine`), so the scope the phone has (`act`) cannot be turned into a shell. A task that fails with the engine's own text flips it to `needs_signin` without running anything, and the server pushes `{"ev":"crew_engine_auth","engine","state":"needs_signin","crewmate"}` (`crewmate` is `null` for the crew user's own sign-in) to every client; a phone with the `read` scope gets it too, also behind a Mac's relay (wrapped in `crew_event`). No app acts on that push yet: the settings screen reads `crew_engine_status` each time it opens. The login terminal is audited (`engine_login_started`, with who asked), never its keystrokes. Behind a Mac's relay the status works and the login does not (terminals are never relayed): pair the phone to the crew server.

## Crewmates

You manage crewmates from Atlas Desktop, Atlas Mobile, Telegram or the hostd protocol ([Reference](#reference)). A crewmate has:

- **name**: 1 to 40 characters.
- **role**: up to 2000 characters, prepended to every task as context.
- **agent**: `omp`, `claude`, `codex` or `opencode`, with an optional model and provider.
- **mode** (`approval` in older versions): `ask`, `edits` or `bypass`; see [Permission modes](#permission-modes). Where it works depends on how the crewmate runs. In a terminal (no `engine` set), Claude Code and Codex ask through their hook and omp through an approval extension Atlas writes into the crewmate's directory (fail-closed: an error or timeout denies the call). With a headless `engine`, `claude` and `omp` ask by themselves, and hostd stands in front of `codex` and `opencode` ([Engines behind the gate](#engines-behind-the-gate)): all four take `ask`, `edits` and `bypass` (`approval_supported: true` in `crewmate_list`).
- **project**: a Git URL (cloned once per server and checked out as a per-crewmate worktree) or a path on the server. Default working directory: `<crewmate dir>/work`.
- **memory**: a markdown file (up to 64 KiB) the agent reads and edits across tasks.
- **look**: see [Crewmate look](#crewmate-look).
- **automations**: see [Automations](#automations). Older scheduled routines (5-field cron) became schedule automations (see [One gate in front of every start](#one-gate-in-front-of-every-start)).

Crew-level settings (`crew_settings_get` / `crew_settings_set`): `short_replies` (default on) summarizes long replies, optionally with `short_replies_model`; `max_agents` (default 4, at least 1) is how many agents the server runs at once; `agent_memory_max` (bytes, at least 64 MiB, `0` back to the default) is the memory one agent may use ([below](#one-linux-user-per-crewmate)); `default_approval` and `allow_bypass` ([Permission modes](#permission-modes)). `crew_settings_get` also returns `memory_cap`: `{available: true, bytes}` or `{available: false, reason}`. Stored in `<hostd dir>/crew.json`.

`heavy_memory_max` (bytes, at least 64 MiB, `0` back to the default) is the memory every gate may use together, outside the agents' own caps ([below](#one-linux-user-per-crewmate)); `crew_settings_get` also returns `heavy_memory` with what applies now.

A new crewmate starts with a short setup conversation (project, role, engine sign-in) in its chat.

### Groups

A crew server can run the crews of several projects. A **group** is one project's crew on one server: a name, the repositories of its project and its members. A crewmate is in one group or in none; one in none is in the **default group**, which has no file, so a server that never made a group works exactly as before and needs no migration. A group lives on one server; Atlas Desktop and Atlas Mobile list the groups of every server side by side, each naming its server. [Teams](#organization-teams-charters-and-reports-to) are built inside a group. Design: [crew-groups.md](architecture/crew-autonomous-organizations/crew-groups.md).

- **Files, not fields.** `<hostd dir>/groups/<id>.json` (id, name, `projects`: https repository URLs normalized like `public_url`, `created_at`; 0600) and `<hostd dir>/crew/<crewmate id>/group.json` (`{"group": "<id>"}`). Neither is a field of `crew.json` or `crewmate.json`, so a hostd rolled back to a version before groups leaves them, and every member, as they are.
- **Names.** 1 to 40 characters, unique on the server without regard to case.
- **Delete** is refused while the group has members (`crew.group.not_empty`): move them out with `crewmate_set_group` first.
- **Repositories bound the group.** A group with `projects` keeps its members inside them: `crewmate_update` with a Git `project`, `crewmate_triggers_set` and an `add_trigger` card the owner accepts are refused with `crew.group.project_outside` (`args: {group, project}`, the repository's normalized URL) when the repository is not one of them, and so is `crewmate_set_group` for a crewmate whose project or GitHub automations are already outside. Repositories are compared as normalized URLs (`git@github.com:o/r.git`, `.git` and letter case do not matter); a folder project names no repository and is never bounded. Every GitHub event is checked against the group of the automation's crewmate before a task is queued, by the poll and by a webhook delivery alike: an event of another repository (an automation that was inside the group when it was made, then the group's repositories changed) starts nothing and leaves one `trigger_skipped` audit line on the crewmate with `reason: "repo_outside_group"`, `repo`, `trigger_id` and `group`; the poll marks it seen, so it is not audited again. A group with no `projects`, and the default group, bound nothing, as before. The owner edits a group's repositories in Atlas Desktop (the group's header in the Crew sidebar) and Atlas Mobile (the group's header on the Crew tab), or with `group_update`.
- Every change is audited (`group_created`, `group_updated`, `group_deleted` crew-wide; `config_changed` with `field: "group"` on the crewmate) and pushed as `group_changed`, also when a member crewmate is deleted. A crewmate's own process can neither read nor change groups (`crew.group.forbidden`).

**What a group carries for its members** ([#805](https://github.com/codeatlasdev/atlas/issues/805), the `group_config` capability). Each is a file of its own under `<hostd dir>/groups/<id>/`, so a secret never sits in the file `group_list` reads and a rename never races a secret write.

- **Instructions** (`groups/<id>/instructions.md`, `group_instructions`, `group_instructions_set {id, text}`, at most 10000 characters, blank removes them). When a task's prompt is built, the group's text goes before the member's role, whole: it is not counted against the role's 2000 characters, and the next task of every member reads the new text without a change to any role. Rules that belong to the repository stay in its `AGENTS.md`; the instructions carry what only the crew needs. A crewmate of no group gets none.
- **Secrets** (`groups/<id>/secrets.json`, 0600, `group_secrets {id}` lists the names, `group_secret_set {id, key, value}`, `group_secret_delete {id, key}`). The names are environment variable names (up to 100 per group, a value up to 16 KiB). Every member's agent gets them in its environment; **a member's own secret of the same name wins**. A value is returned by no command, appears in no audit line (`group_secret_set` and `group_secret_deleted` name the secret and the group, never the value), no event and no export: `atlas crew export` carries `groups/<id>/secrets.json` only with `--with-secrets`, like a crewmate's. A crewmate's audit redacts the group's values as it does its own. A secret still counts as the crewmate's own `GITHUB_TOKEN` for the GitHub App: a member that gets one from its group does not use the App's identity.
- **Defaults for new members** (`groups/<id>/defaults.json`, `group_defaults_set {id, defaults: {mode?, engine?, authors?}}`): the permission mode, the engine and its model, and the `authors` a `github` automation of the member gets when it names none. `crewmate_create {…, group}` puts the new crewmate in that group (`crew.group.not_found` for an unknown one) and fills in only what the request leaves out; a request that names a mode or an engine keeps it (the same engine without a model takes the group's). The defaults are checked when they are set, by the rules of `crewmate_create` (a mode the engine can ask under, `bypass` only when the crew allows it, known author kinds). **Never retroactive:** an existing member keeps its settings when the defaults change; the automation authors a member took are kept in its own `defaults.json`.
- Every change is audited (`group_updated` with `field` `instructions` (the character counts, not the text) or `defaults`, `group_secret_set`, `group_secret_deleted`) and pushed as `group_changed`. On the phone, reading is `read` and changing is `act`; a secret is sent after Face ID, like the one a card asks for. Atlas Desktop (the gear in the group's header in the Crew sidebar) and Atlas Mobile (the group's header on the Crew tab) edit all three, only when `info.caps` lists `group_config`. A crewmate's own process cannot use them (`crew.group.forbidden`).

### Organization: teams, charters and reports to

A group is the organization of one project ([#698](https://github.com/codeatlasdev/atlas/issues/698), the `crew_org` capability; design: [organization.md](architecture/crew-autonomous-organizations/organization.md)). Inside it you can say who works with whom:

- **Mission.** A group has an optional `mission` (at most 500 characters, `group_update {id, mission}`; `""` takes it off).
- **Teams.** A **team** is a subset of one group's crewmates with a name, a mission and a policy (`team_create {group, name, mission?}`, `team_update {id, name?, mission?}`, `team_delete {id}`, refused with `crew.team.not_empty` while it has members). Up to 20 per group, names unique in the group without regard to case. A crewmate is in **at most one** team, and a team never crosses groups. **Only a real group has teams**: a crewmate of the default group has none, so create a group and move it in first (`crew.org.no_group` says so).
- **Reports to and charter.** `crewmate_org_set {id, team?, reports_to?, charter?}` sets a crewmate's team, the crewmate it reports to (of the same group, no cycles, a chain of at most 8 managers) and its **charter**: a `mission`, `owns` (up to 20 path patterns) and `escalation` (when to stop and ask, whom). `null` takes a key off. Only the owner sets them: a crewmate's own connection is refused (`crew.org.forbidden`).
- **The prompt.** The next task of a crewmate that has any of it starts with a short block after the group's instructions and before its role: its group and mission, its team, whom it reports to and manages (other crewmates by id, their names as quoted labels), its charter. A crewmate with none gets the prompt it always got. The text says what the structure is and grants nothing.
- **`reports_to` is not permission.** An edge does **not** let a manager hand work to its reports, or the reverse: [delegation](#delegation) is still the owner's `delegation` section of the crew policy, and a pair no rule names is held. The crewmate's settings have two explicit buttons (`crewmate_org_allow_delegation {id, to: "reports" | "manager"}`) that write `allow` pairs into that section, audited as `config_changed` with who did it. A phone cannot (it is a policy write).
- **Team policy.** A team has its own policy file, `<hostd dir>/crew/policy/teams/<team id>.json`: the same format as the crew's with `rules` and `budget` only (`crew_policy_set {scope: "team", id}`; `crew_policy_get {scope: "team", id}`). It applies to **every member**, on top of the crew's, the project's and the crewmate's: the most restrictive matching rule wins and a member's budget is the narrowest of crew, team and crewmate. A task a member delegates is bound by the member's team rules like any of its other rules. A crewmate's settings show its team's policy, read-only; `crew_policy_get {scope: "crewmate"}` carries it as `team`. A team policy file that cannot be read holds every call of its members (`policy.unreadable`) until it is written again, and so does a member whose own place cannot be read (its `org.json`, its group membership or its team's file): the team's rules might apply, so a person is asked. **A team's policy file is never deleted by hostd**: deleting a team (or its group) leaves it on disk; team ids are never reused, so what is left binds nobody and your rules stay recoverable.
- **Files, not fields.** Teams are `<hostd dir>/groups/<group id>/teams/<team id>.json`, a crewmate's place is `<hostd dir>/crew/<crewmate id>/org.json` (`{team?, reports_to?, charter?}`), a group's mission is a key of its file. None is in `crew.json`, `crewmate.json` or `group.json`. Read back, a team counts only while its file is in the crewmate's current group and a manager only while it is a crewmate of the same group and on no cycle; anything else reads as absent and is **left in the file**, so moving a crewmate to another group or deleting its manager changes nothing on disk and moving back restores its place.
- **Rollback.** A hostd rolled back to a version before this one leaves all of those files as they are and lists them again when it comes forward, but it does not read `policy/teams/`: **a team's rules do not bind on an older hostd**. Put the rules that must survive a rollback at crew, project or crewmate scope.
- **Export and import.** A group export (`atlas crew export --group <id>`) carries its teams and each member's place (archive format 3, which an older atlas refuses with "update atlas"); `--rename` gives teams and crewmates new ids and the edges follow. A team's policy file does not travel: set it on the new server. `atlas hostd --crew-import` names each team that had rules where it was exported, so you know which arrive without them.
- Every change is audited (`team_created`, `team_updated`, `team_deleted` crew-wide; `config_changed` with `field: "org"` on the crewmate) and pushed as `group_changed` and `crewmate_updated`. `crewmate_list` entries carry `org` only for a crewmate that has a place, `group_list` entries carry `mission` and `teams` (each with its members and a summary of its policy). On the phone reading is `read` and changing is `act`, with one exception that protects your rules: a phone cannot take a crewmate out of a team (or out of its group, or set its team to another) when that team has rules or a budget, and cannot delete such a team (`crew.org.policy_bound`: "change this on the desktop"). Every one of these changes is audited with who asked (`by`, `actor`). Teams and a charter only carry the keys this version knows: a client or an archive cannot plant others.

Atlas Desktop shows it in a fourth Crew view, **Organization**: a lane per group, a column per team, the crewmates placed by who they report to with what each is doing now, and the delegations in flight as dashed lines (arrow keys follow the lines; a list mode shows the same as an outline). The group's header has the teams button (mission, teams, team policy) and a crewmate's settings have an Organization section. Atlas Mobile has an **Organization** page from the Crew tab (an outline by group and team, with the same editing except policy) and an Organization row in a crewmate's profile.

### Agent slots and memory caps per group and per crewmate

The server's `max_agents` is shared out by group, and the memory cap by crewmate (cap `crew_limits`).

- **Slots.** A group may have `max_agents` (`group_update {id, max_agents}`, at least 1; `0` takes it off). A task takes a slot of the server and one of its group: a group limited to 2 never runs a third agent, and the others keep their slots. Every crewmate that is in no group, or in a group with no `max_agents`, shares what the limited groups leave (the server's `max_agents` minus the sum of theirs; none if they take it all, and then those tasks wait). The server refuses limits that do not fit, from either side (a group's going up, the server's going down) with the coded error `crew.group.slots_over_server {sum, server}`, and stores nothing; `crew_settings_get` has `group_slots`, the sum.
- **What a waiting task says.** `waiting_for: "group busy"` when its group's slots are taken and the server has room (a group as large as the server's whole limit, and a server with no limited group, say `"server busy"` as before). Raising a limit starts the waiting tasks at once.
- **Memory.** A group may have `agent_memory_max` (`group_update`, bytes, at least 64 MiB, `0` takes it off) and a crewmate its own `memory_max` (`crewmate_limits_set {id, memory_max}`, same rules; listed as `limits` in `crewmate_list`, stored in `crew/<id>/limits.json`, never a field of `crewmate.json`). The agent's cap is the crewmate's, else its group's, else the server's (`agent_memory_max`, or the computed default), written as the leaf's `memory.max` at once (a running agent's too). The kernel's kill says which setting set the cap: **"ran out of memory (cap 1.5 GiB); raise the crewmate's memory_max"**, `raise the group's agent_memory_max` or `raise agent_memory_max`.
- **The sum.** `crew_settings_get` has `memory_budget: {caps_sum, mem_total, over}`: the caps of the agents that can run at once added up (for each group the `max_agents` largest caps of its members, never more than the server's `max_agents`; archived crewmates do not count), next to the machine's memory (`null` where hostd cannot read it), and `over` when the sum is more than it. Settings on the desktop and the phone show it and warn. The caps are per agent: nothing stops two agents that both reach theirs.
- A group exported to another server carries neither limit (they are sized to the server that holds them).

### Several tasks of one crewmate at once

A crewmate runs one task at a time unless it has a `concurrency` (`crewmate_limits_set {id, concurrency}`, 1 to 8, default 1; `0` takes it off; stored in `crew/<id>/limits.json`, listed in `limits`; only a crewmate with a Git project, else `hostd.invalid_argument`). With `concurrency: N` up to N of its tasks run at once, and each works in **a worktree of its own**, `<crewmate dir>/tasks/<task id>` (`/var/lib/atlas-cm/<slug>/tasks/<task id>` for a crewmate that runs as its own user, made by the crewmate's git in its clone; provisioning makes `tasks/`), a linked worktree of the crewmate's clone at the task's base on a branch `atlas/<crewmate id>/task-<task id>/<base>`. No task sees another's branch or uncommitted changes. When the task ends (done, failed or cancelled) its worktree is removed and what it left (edits, new files, commits no remote has) is kept on `crew/<crewmate id>/leftover-<task id>` and audited (`leftover_saved`), never discarded. A task a restart interrupted resumes in its own worktree. Shared by the tasks: the crewmate's memory file and secrets. A crewmate with `concurrency: 1` keeps working in its one tree, each task starting clean at its base ([above](#a-clean-tree-for-every-task)).

- **Slots.** Every concurrent task takes a slot of the server and one of its group, like any agent: with `max_agents` reached the next one waits (`waiting_for: "server busy"`, or `"group busy"`).
- **Memory.** The crewmate's leaf holds all its agents, so its `memory.max` is the cap (its own, its group's or the server's) times `concurrency`; `memory_budget` counts it that way. An OOM kill ends every agent of the leaf and names that total.
- **No services.** Two `atlas dev` of one repository on one server are an open question ([#695](https://github.com/codeatlasdev/atlas/issues/695)): until it is answered a task that runs beside others is told not to start services.
- `crewmate_list` carries `running_tasks` (every running task, oldest first) while more than one runs; `running_task` stays the oldest. Pausing a crewmate or its group cancels all of them.

## Tasks and approvals

A task is one prompt (and, optionally, [images](#images-on-tasks)). Sources: `mobile`, `desktop`, `telegram`, `routine`, `trigger`. A crewmate runs one task at a time (in a pty, or as headless engine turns); the rest queue. A task waits queued while its crewmate runs another one, and also while the server already runs `max_agents` agents (the task says `waiting_for: "server busy"`, or `"group busy"` when its [group's slots](#agent-slots-and-memory-caps-per-group-and-per-crewmate) are the ones taken, and the chat shows it); a task that only waits for you (a GitHub login, an action card) holds no agent slot. Checking the project out is part of the task: every `git` call has a 120 s deadline and is killed with the processes it started, the checkout lock is per repo (two repos check out at once), and cancelling the task during the checkout stops it and never starts the agent. A task ends `done`, `failed` or `cancelled`, with a hard cap of 2 hours (the agent and the processes it started are killed when it passes). Prompts are 1 to 20000 characters (counted as characters, not bytes; longer ones are refused, also from Telegram), and names and roles are limited the same way. While it works, the steps the agent reports show live in the chat, grouped under the title it set for itself.

A task can also stop and wait for **you** (`waiting_action`): connect GitHub, provide a secret, answer a question, choose an option, sign an engine in, decide on work the [guards](#guards-against-the-agent-itself) refused, or show a [UI task](#ui-tasks-and-proof) that came back without proof. Answers go through `crewmate_action_answer`; every choice card (a `choose` action and an `ask_user` question) ends with an **Other…** option that Desktop and Mobile add themselves, whatever the agent offered: it opens a field, picking it sends nothing, an empty or blank text cannot be sent, and the typed text goes to the agent as the answer (`crewmate_action_answer {value}` for a `choose`, `crewmate_answer {text}` for an `ask_user`; hostd takes any text, so no client or server upgrade is needed). Permission and approval prompts and the other action cards never get it. A secret is written to the crewmate's `secrets.json` and never stored in the task. An agent proposes an action by ending its turn with a line `ATLAS_ACTION: {...}`.

### Command ids

A phone on a mobile network, Telegram and a voice answer all retry. `crewmate_task`, `crewmate_answer`, `crewmate_action_answer`, `crewmate_cancel` and `agent_approve` take an optional `command_id` (1 to 128 printable characters; a client makes one per user action and sends the same one when it retries that action). The first call acts and answers as usual. A repeat with the same id, from any connection and also after the server restarted, does not act again: `crewmate_task` answers with the task the first call made (same id, still one task in the queue), and the others answer `{}` instead of "already answered" or "not found". A call that failed leaves nothing behind, so its retry is a new attempt; an id used by another command is refused. Two copies that arrive together run once.

hostd keeps a receipt per crewmate in `receipts.jsonl` (its own file next to `tasks.jsonl`, not a field of `crewmate.json`): the command id, the command's name and the id of its result (the task, the question or the request). **Never the prompt, the answer or any other text.** Receipts older than 7 days are dropped and at most 2000 are kept. An `agent_approve` for a terminal's prompt (not a crewmate's) has no receipt log and acts as before. Atlas Desktop and Atlas Mobile send a fresh id per action and keep it until the action succeeds, so a retry after a lost reply reuses it; a Telegram message becomes a task with the id `telegram:<chat>:<message>`, so an update Telegram delivers again after a restart is one task. `info.caps` lists `command_ids`; an older server ignores the argument.

### What a task record holds

Besides its prompt, state and steps, a task carries a `run` object that names where it comes from and what it waits on. It is absent from the log and from `crewmate_tasks` while it has nothing to say (a task a person sent, running), so a log written before it existed is read and written back byte for byte. Clients that do not know it ignore it; `state` is not changed by it (no new values).

| Field | Meaning |
|---|---|
| `parent` | `{crewmate, task}`: the task this one was derived from. Set on a task a crewmate-chain trigger starts (it also lists the crewmates in `chain`) and on a [delegated task](#delegation) |
| `depth` | how many derivations lie between this task and the one a person or an event started; absent for 0 |
| `taint` | `{source, reason}`: set when the task descends from text a stranger can write. `source` is `github` or `webhook`, `reason` is `no_auto` (the trigger did not opt in to `allow_auto`). Every task derived from a tainted one carries the same taint |
| `waiting_on` | `{kind, ref}` while the task is blocked: `approval` with the request id of a tool call held for a person (cleared by the allow, the deny, the timeout, a cancel or the end of the task), `input` with the id of an `ask_user` question (cleared by `crewmate_answer`), `budget` with the limit that parked it (cleared by the answer of its card, [Budgets](#budgets)). `child` with the id of the task this one delegated to and waits for ([Delegation](#delegation)); it is cleared when that task ends |
| `budget` | `{tokens?, usd?, wall_minutes?}`: what the task may spend. `wall_minutes` is the limit it runs under ([Budgets](#budgets)); `tokens` and `usd` are the carve of a delegated task ([Delegation](#delegation)); hostd checks them before every further turn |

`run` is written with the task, so it survives a restart; `waiting_on` does not (the prompt or the question belonged to the agent that is gone, see [What survives a restart](#what-survives-a-restart)); the lineage and the taint do. An older hostd (after `atlas crew update --rollback`) that compacts `tasks.jsonl` drops `run`: the tasks stay, the record does not.

### A clean tree for every task

A crewmate keeps one work tree (`work/`), and every task starts from its **base** in it, never from the branch and the changes the last task left. The base is the project's branch (`project.branch`, else the remote's default); for a task about a pull request's own work (`ci_failed`, `ci_passed`, `pr_review_comment`, `pr_opened`, `pr_synchronize`) it is the pull request's branch, when the remote has it. Before the agent starts, hostd fetches, then checks the base out (a branch of its own that follows `origin/<base>`, so it is the newest commit of it) with nothing modified. Ignored files (`target/`, `node_modules/`) stay, so a build is not cold at every task.

What the last task left is **kept, never discarded**: uncommitted changes and new files are committed, and commits no remote has (on the branch the task was left on, or on the crewmate's own branch) are kept as they are, all on a branch `crew/<crewmate id>/leftover-<task id>` (the task that left them). The new task's audit has a `leftover_saved` entry naming the branch (`task_id` is the new task, `left_by` the one that left it). Look at it with `git branch --list 'crew/*'` in the project's shared clone (`<hostd dir>/projects/<slug>`), or in `work/` of a crewmate that runs as its own user; push it or delete it when you are done. If hostd cannot keep what is there (a hook refuses, the disk is full) the task fails with the reason, and the tree is left as it is. A task a restart interrupted, or one that waited for an answer, continues in its own tree and is not reset. A crewmate whose project is a folder on the server (`path`) works in that folder as it is: it is brought up to date when clean (as before) and never moved to another branch or cleaned.

**Leftover branches are pruned.** A leftover branch is kept for 30 days from when it was saved, or for as long as the task that left it is still queued, running or waiting for an answer, whichever is later, and a crewmate never keeps more than its newest 50 (a branch past the 50th goes even when it is recent). The prune runs when a task starts, in the tree that was just prepared (as the crewmate, through the spawn helper, for one that runs as its own user), and each branch it removes is audited as `leftover_pruned`. Hostd writes down what it saved in `crew/<id>/leftovers.json` (the branch, the commit and the time), and removes only a branch with a line there that is still at that commit: a branch that has an upstream or a remote-tracking branch of the same name (you pushed it), a branch checked out in any tree, a branch with a commit someone added by hand, and a branch hostd did not save (made by hand, or saved before this existed) are never touched. Push a leftover branch to keep it for good.

A crewmate that runs as its own Linux user does the same in its own clone, as that user, through the spawn helper (`checkout`, `add` and `commit` are in its list of git subcommands; the commit is Atlas's, authored `Atlas crew`).

### Guards against the agent itself

A task that ends well is checked before it is `done` (`runner/guard.rs`), because "finished" is also what an agent says when it made the checks pass instead of the code. The guards read the crewmate's work tree and its own words:

| Guard | Refused when |
|---|---|
| Weakened tests | The diff against the task's base (the branch's upstream, else `origin/HEAD`; committed and uncommitted work both count) removes assertions from a test file (`assert!`, `assert_eq!`, `expect(`, `.should`…, counted removed against added), deletes a test file or a test function, adds a skip (`#[ignore]`, `.skip`, `it.only`, `xit`, `skip:`, `@Skip`), or loosens a limit in any file: `timeout`, `threshold`, `budget`, `max_bytes`, `max_warnings`, `waiver(s)`, `tolerance`, `retries`… raised, and `coverage_threshold` / `fail_under` lowered. Rust, TypeScript/JavaScript and Dart |
| Stray files | A new untracked file is a scratch name (`probe*`, `scratch*`, `tmp*`, `temp*`, `debug*`, `repro*`, `playground*`, `*.orig`, `*.rej`, `*.bak`, `*.log`) or sits in a `tmp`/`scratch`/`probes` folder; sits at the repository root where the repo tracks no file of that extension; or sits in a new folder whose parent folder the repo does not track either (a feature may add one folder next to tracked ones, not a tree of them). A new source file next to its siblings is expected, and so is anything under `.atlas/` (Atlas's own files, such as task attachments). A command that redirects or `tee`s into `/tmp` or `/var/tmp` is refused too: git cannot see those files, the tool calls can |
| Invented references | A `#N` in the task's commits, in the reply, or in a command that publishes text (`gh pr`, `gh issue`, `gh api`, `git commit`) does not exist in the project's GitHub repo (checked through the same GitHub API the GitHub triggers use), or could not be checked |
| Unproven claims | Not a refusal: a sentence of the result that says something was verified, tested, passes or compiles is removed, and a note says what was removed, unless a command of this task ran a test or check (`cargo test`, `bun test`, `bun run check`, `flutter test`, `pytest`, `go test`…) and printed output with no failure in it |

Atlas learns what a command printed from the agent's own reports. Claude Code's `post_tool_use` carries it (`tool_response`). omp reports it when a call ends (`tool_execution_end`: the result's text and whether it failed): a terminal omp crewmate sends it through the status extension (`atlas setup omp --apply` rewrites it; before that omp still reports the commands but not their output, so its claims count as unproven), and an omp crewmate with an engine reports it on its RPC stream, which hostd reads itself. A result the tool marked as an error never proves a claim, whatever it printed. Output is kept to its last 16 KiB. A claim whose command has no recorded output counts as unproven. The commands are kept in memory per task and dropped when it ends; after a server restart the evidence is gone and the claim is judged without it. Engines that report nothing through a hook or a stream hostd reads (a headless `codex` or `opencode`, or a `claude` whose hooks `atlas setup claude-code` has not installed) leave no evidence, so their claims are removed.

**Steps and audit of a headless engine.** A task on a headless engine records what a terminal task does, from the engine's own output: one step per finished tool call (the tool and its first argument, such as `Bash ls -1`, the same text a terminal agent's hook gives), pushed to clients as a `crewmate_task` event while the task runs, and one `tool_call` audit line with the full input. `claude` runs with `--output-format stream-json --verbose` (the `tool_use` and `tool_result` events), `codex exec` with `--json` (`command_execution`, `file_change`, `mcp_tool_call` and `web_search` items; a shell command is shown without codex's `<shell> -lc` wrapper), `opencode run` with `--format json` (`tool_use` events) and `omp` through its RPC stream (`tool_execution_end`). A call that failed (a non-zero exit, an error result) feeds the guards as a failure, as above. A task keeps its first 50 steps; the audit keeps every call.

A refusal parks the task as `waiting_action` with a `refused` action, `{"kind": "refused", "reasons": ["…"]}`, shown by the action card on the desktop and the phone and as a Telegram message with **Override** and **Retry with reasons** buttons. Answer `crewmate_action_answer` with `"override"` (accept the work as it is: the task ends `done`) or `"retry"` (the task runs again from the start with the reasons added to its prompt; you may attach images to a retry, see [UI tasks and proof](#ui-tasks-and-proof)). Any other value is an error and the task keeps waiting. A refusal survives a restart like any other card. An agent cannot raise a `refused` action itself: an `ATLAS_ACTION` line of that kind is ignored. The audit records `task_refused` (with the reasons) and `refusal_overridden`.

### UI tasks and proof

A task marked **`ui`** changes what people see, so it only ends `done` with at least **2 images the agent attached itself** (its `capture` tool, before and after, top and end of the page). An image *you* sent with the prompt never counts: the proof is what the agent looked at. A `ui` task that finishes with fewer parks as `waiting_action` with a `prove_ui` action, `{"kind": "prove_ui", "reason": "Could not prove it: this is a UI task and the agent attached 1 of 2 captures. …"}`, shown on the same card as a refusal. The gate runs after the [guards](#guards-against-the-agent-itself): work the guards refused and you overrode still has to show itself.

Mark a task `ui` with `crewmate_task {ui: true}`, with a leading `/ui ` in the desktop composer or in Telegram (`/ui /task Ana restyle the header`, or `/ui restyle the header` for a single crewmate), or let the agent do it with the `set_ui` MCP tool when the task turns out to change the interface. The mark only turns the rule on: an agent cannot take it off, and cannot raise a `prove_ui` card itself (an `ATLAS_ACTION` line of that kind is ignored). A `/ui` with no message after it is not a task: Telegram answers with how to use it (`Usage: /ui <message>, or /ui /task <crewmate-name> <message>` in English) and the desktop composer says to add a message and keeps what you typed; nothing is queued either way (a photo captioned `/ui` still works, the image is the content).

The card shows the agent's captures (thumbnails you tap to enlarge) and the reason, on Atlas Desktop, Atlas Mobile (the task's card in the chat and the Crew tab's Captain's call) and Telegram (the images as one media group of at most 10, the newest, then the message with the buttons). Answer `crewmate_action_answer` with:

- `"override"`: accept the work as it is; the task ends `done`. Overriding the guards' `refused` card does not waive the proof: a `ui` task that is still unproven then gets its `prove_ui` card, and that card's override is the final word. This holds the same way for a card that was waiting when hostd restarted: after the restart `override` is the owner's explicit choice (audited as `refusal_overridden`) and `retry` runs the task again and checks the proof when it finishes.
- `"retry"`: the task runs again from the start with the reason in its prompt. You can attach new images to a retry (`attachments`, uploaded like a task's, for a screenshot with the broken part circled): they are stored on the task as yours, staged in the agent's work dir and named in its prompt. Images with an `override`, or with an answer to any other card, are refused and the card keeps waiting.

The agent's captures are the task's `attachments` with `"source": "agent"` (yours have no `source`); they are stored through the same code as your images, so the same checks apply (png, jpeg, webp or gif by the bytes). An agent may attach up to 32 per task (one `capture` call makes up to 16); your own cap stays 4. The audit records `task_unproven_ui` (`task_id`, `reason`, `captures`).

### Images on tasks

A task can carry up to **4 images** of at most **5 MiB** each (png, jpeg, webp or gif), for the cases where words fail: a screenshot with the broken part circled, a photo of a screen. Send them from Atlas Desktop (the **+** in the composer, or paste a screenshot), Atlas Mobile (the image button: camera or photo library) or Telegram (send a photo).

- **The bytes decide, not the sender.** The type is read from the file's first bytes: a script named `shot.png`, an SVG or a PDF is refused with its name, whatever mime the client declared. An empty file, more than 4 images or one over 5 MiB refuses the **whole** task (nothing is queued, nothing is left on disk). The file name is reduced to one safe path component (`../../x`, an absolute path or a backslash path cannot leave the task's folder) and made unique (`shot.png`, `shot-2.png`); its extension follows the bytes.
- **Where they live.** On the crew server, under the crewmate: `attachments/<task id>/<name>` (see [layout](#reference)). At each start of the task they are also copied into the work dir as `.atlas/attachments/<task id>/<name>`, and that directory is added to the checkout's local `info/exclude` so an agent's `git add -A` never commits your screenshots (the project's own `.gitignore` is not touched). The prompt tells the agent the paths and to look at them first; that line is written by hostd and comes before the task text, so a hostile task body cannot imitate it.
- **On the wire.** A protocol line is at most 1 MiB in both directions, so an image of at most 256 KiB goes inline in `crewmate_task` (`data_b64`); a bigger one is uploaded first with `crewmate_attachment_put` (pieces of at most 512 KiB, in order, the whole capped at 5 MiB) and named by its `upload` id in `crewmate_task`. The apps read an image back with `crewmate_attachment` in pieces. Both go over the channels that already exist (the desktop's SSH tunnel; the phone through your Mac's `crew_call`). **The push relay never sees an image**: a push carries only its kind.
- **Unfinished uploads are bounded.** An app killed mid-send or a dropped network leaves an upload behind, so the crew server never keeps one for good: an upload with no new piece for **1 hour** is deleted (each piece renews it) at the next upload of that crewmate and when the crew server starts, and a crewmate holds at most **8 unfinished uploads** (2 tasks' worth): a *new* upload past that is refused with `too many unfinished uploads (8); send the task or wait`, while continuing one that exists is always allowed. With the 5 MiB cap per upload that bounds what any client can leave on the disk to 40 MiB per crewmate.
- **Phones.** Fetching an image is `read`, sending one is `act` (the same as sending a task), so a phone granted `act` only can send an image but is told `forbidden: read` when the thread asks for it back, and shows that image as "Tap to retry". Photos are scaled to at most 2048 px and re-encoded at 85 % quality on the phone before they are sent.

### Approvals

With `approval: ask`, a tool call pauses the task and waits up to 30 minutes for `agent_approve {pane, req, allow}`; the pane key is `crew:<crewmate id>:<task id>`. The wait only starts when someone can answer now: a connected desktop client, a connected phone, or a linked Telegram chat. A registered push token alone does not count (that phone may be offline). Otherwise the prompt is denied at once, so set one of them up before relying on an `ask` crewmate. Claude Code and Codex: re-run `atlas setup claude-code|codex --apply` once so their hook uses the matching 1805 s timeout.

Only an explicit **allow** runs the tool. Every other end blocks it and says which: the owner denied it, nobody answered in time (audited as `approval_decision` with `decision: deny` and `source: timeout`, and the owner is told), or the request itself failed. A headless `claude` crewmate gets the same: a prompt nobody answered is a denial ("nobody answered the approval request"), never an allow. The waits are one chain, each outliving the one inside it so the innermost says what happened: hostd waits 30 minutes, the omp approval extension 60 s longer, and omp 60 s longer than that. omp puts its own limit on every extension `tool_call` handler (`extensionHandlers.toolCallTimeoutMs`, 30 s by default, and a `fetch` to hostd is not one of the dialogs it excuses), so the `--config` overlay Atlas passes to each crewmate's omp raises it (`omp-crew.yml` in the crewmate's directory, rewritten at the next turn); before that, an omp crewmate's approvals answered after 30 s failed with `omp-approval.ts timed out after 30000ms` even when the owner allowed them. An omp that does not know the setting (older than the 18.4 line, where it exists) keeps its 30 s.

### Permission modes

A crewmate's **mode** is what its agent may do without asking you, and you change it while it works (Atlas Desktop, Atlas Mobile, Telegram `/mode`, or `crewmate_set_approval {id, mode}`):

| Mode | What runs without asking |
|---|---|
| `ask` | nothing |
| `edits` (Accept edits) | file edits inside the crewmate's work tree |
| `bypass` | every tool call, except the rails below |

A switch applies to the **next tool call**, and a call already waiting is decided again at once (the audit shows `source: mode` and who switched). Only an owner client switches: Desktop, Mobile (scope `approve`) and the owner's linked Telegram chat; a crewmate's own process (an `atlas` run inside its agent names itself `crewmate:<id>`) is refused with `crew.approval.forbidden`, and the hook routes a crewmate token opens have no such command. `crew_settings` has `default_approval` (the mode new crewmates start in, default `ask`) and `allow_bypass` (default `true`): with it off, Bypass is refused everywhere and every crewmate in it goes back to `ask`. The old `approval: ask|auto` still reads (`auto` is `bypass`) and `crewmate_list` still sends it (`auto` exactly when `mode` is `bypass`).

**hostd decides every call.** An engine that can ask (`claude`, `omp`) is always launched in ask mode, explicitly, and never with a bypass flag: claude with `--permission-mode default --permission-prompt-tool mcp__atlas__approve`, omp with the approval extension and never `--auto-approve`, so a dotfile cannot widen it and every call that needs a decision reaches hostd. **Which Claude settings a crewmate's claude reads: none.** A rule in `permissions.allow` or a `PreToolUse` hook that allows a call makes claude run it without asking the permission-prompt tool, and hostd would never see the call, so a headless claude is started with `--setting-sources ""`: it loads neither `.claude/settings.json` nor `.claude/settings.local.json` of the work tree (a stranger's branch can carry them) nor the crewmate's own `~/.claude/settings.json` (the agent can write it), so the plugins that file enables, and their hooks, are not loaded either, and hostd passes no `--settings` file. Its sign-in (`~/.claude/.credentials.json`, so `atlas crew login` keeps working), sessions and transcripts stay in the crewmate's own `~/.claude`; only managed policy settings, which the crewmate cannot write, still apply. A skill's `allowed-tools` and a subagent's `permissionMode` do not skip the prompt tool either (measured on claude 2.1.340). The rails keep `.claude/` protected as before. A terminal claude (a crewmate with no `engine`) needs its hook in the user's Claude settings, so it still reads them. For each call hostd applies, in order: the **rails**; the crewmate's **current mode**; the task's **grants**; otherwise it holds the call for a person, who may **Allow once** (the primary answer), **Allow for this task** (`scope: task`: the same kind of call, for that task only, never the next one; file edits in the tree count as one kind, a command is the exact command) or **Deny**, with an optional `comment` that is delivered to the agent. There is no "always". Nobody answering in 30 minutes denies the call and notifies the owner (a `crewmate_approval_unanswered` push and Telegram); a call nobody can be asked about is denied at once. A terminal agent without an `engine` is not launched with bypass flags either; its hook is answered by the same decision.

<a id="approval-records"></a>**Approval records.** A held call is bound to the exact action. Its `agent_approval` event carries `action_hash`: the first 32 hex characters of the SHA-256 of the tool name (lower case), the file paths it names (relative ones resolved against the work tree, sorted), every other string of its input with the key path that holds it (so the same text under another key is another call), every list of strings also as the argv it joins (keys sorted, so key order does not matter) and its numbers and booleans by key path. A client sends back the hash it showed (`agent_approve {action_hash}`: Desktop, Mobile and the Telegram buttons do, Desktop and Mobile only to a server that reports the `approval_records` capability in `info.caps`); when it is not the hash of the call that waits, the answer is refused with `crew.approval.stale` (`args: {}`, translated by the clients) and the call keeps waiting. A client that sends none is answered as before, and the answer's `approval_decision` and `decided` lines say `hash_bound: false`. Each wait is recorded in `<crewmate dir>/approvals.jsonl` (mode 0600, append-only, flushed to disk, cut back to its newest half past 1 MiB): an `asked` line, then `decided` (`decision`, `decided_by`: [an actor](#who-decided)) or `expired` (`reason`: `timeout`, or `restart`), each with `{id (the req), task, tool, action_hash, rule?, created_at, expires_at, reasked_of?}`; `expires_at` is when the wait ends by itself, 30 minutes after `created_at`. **Allow for this task** lasts 30 minutes: set `grant_ttl_minutes` (1 to 1440) in the crew's policy file (`crew_policy_set {scope: "crew", rules, grant_ttl_minutes}`; writing rules alone keeps it); after that the same call asks again. When hostd restarts with a call waiting, the wait dies with it: at start the record is closed as `expired` with `reason: "restart"`, and when the resumed task makes the same call (same task, tool and hash) the new `asked` line has `reasked_of` and the `approval_asked` audit line has `reasked_after_restart: true`; Desktop and Mobile say "asked again after a restart" on the prompt and in the audit. A prompt a policy rule held names the rule (`rule`).

**Rails no mode removes** (the call is held in `bypass` too, and the prompt says which rail): protected paths (`.git` internals, `.claude/`, `.omp/`, `.codex/`, `.mcp.json`, shell rc files, `.env*`, key files such as `*.pem`, `id_*`, `.ssh/`), checked in the path a tool names and in every word of a command; and tasks started from GitHub or a webhook (`no_auto`) unless the automation sets `allow_auto`. A path is inside the tree after `..` and links are resolved; a URL or `~` path never is.

**What the agent is told.** A short fragment (mode, what runs without asking, the rails, "if denied, find a safer path or ask the user") goes before the prompt of every turn whose agent was not told the current mode: a task's first turn, and again when the mode changed. omp also hears it at once, as a steering message the approval extension injects with the next decision; claude, whose permission tool has no such channel, hears it with the next turn, or in the reason of the next deny. A deny always carries its reason and the person's comment (claude's `message`, omp's block reason). The comment of an **allow** reaches omp as a steering message and claude with its next turn. `codex` and `opencode` hear the fragment with the prompt like claude does; a mode change or the comment of an allow reaches codex at once (the hook hands it back as context) and opencode with its next turn.

**Terminal agents** (a crewmate with no `engine`) are launched the same way: an agent that can ask never gets its bypass flags, and its own ask mode is said explicitly through `ask_args` in `crates/atlas-core/data/agents.json` (`claude --permission-mode default`), so a `defaultMode` in the user's own Claude settings cannot widen what it may do unasked. Its hook is answered by the same decision as an engine's.


### Policy

A **permission mode** says how much a crewmate may do on its own; it cannot say "never `bun run deploy` in ac" or "never push to main". Policy rules can. They live in files hostd owns (not in `crew.json` or `crewmate.json`, which a rollback rewrites):

```
<hostd dir>/crew/policy/crew.json                   : every crewmate of the server
<hostd dir>/crew/policy/projects/<project key>.json : crewmates on one repository
<hostd dir>/crew/policy/teams/<team id>.json        : the members of one team (rules and budget only)
<hostd dir>/crew/policy/crewmates/<id>.json         : one crewmate
```

The project key is the repository's normalized URL without its scheme (`github.com/codeatlasdev/ac`). Files are 0600, in 0700 folders: a crewmate's user cannot read or change the rules that bind it. That guarantee is Unix's: crewmates run as their own users only there (isolation is Unix-only), and on Windows the folder's per-user ACL is all there is.

**Evaluation order** (the first step with an answer wins):

1. **Rails**: protected paths, tasks from GitHub or a webhook: no rule or mode loosens them.
2. **Deny rules**: the call ends; the agent reads the rule's `reason`.
3. **Hold rules**: a person decides, whatever the mode; "allow for this task" does not skip a hold rule.
4. **Allow rules**: the call runs, whatever the mode.
5. **Mode**: `ask`, `edits`, `bypass` as before.
6. **Task grants**: an allow-once or allow-for-task from a person.
7. **A person**: the approval prompt.

The most restrictive matching rule wins across the three files and the shipped defaults. With no policy files the behaviour is exactly what it was before.

**Task origin.** Rules can apply to only some origins:

| Origin | The task was started by |
|---|---|
| `owner` | a person on one of the owner's own channels: Desktop and the CLI (the owner's computer), a paired phone, the owner's linked Telegram chat |
| `automatic` | something the owner configured: schedule, interval, routine, file, service trigger |
| `delegated` | another crewmate: a crewmate chain trigger or `crewmate_task` from a crewmate's connection |
| `stranger` | text a stranger can write: a GitHub event or a webhook body |

Telegram counts as the owner's: only the chat linked by `crew_telegram_link` can send a task, so it is the owner typing, the same trust as a paired phone (open question Q7). A task from anything else is not: a schedule, interval, routine, file or service trigger is `automatic`; a crewmate's `crewmate_task` or a chain trigger is `delegated`; a GitHub event or a webhook body is `stranger`. The origin is stored on the task (`started_by`) where the task is made; a task with none (every task written before policy) is the owner's.

**Shipped defaults** apply to `automatic`, `delegated` and `stranger` tasks (never the owner's own tasks in Bypass; Q7 of the architecture study):

| Rule id | What it matches | Effect |
|---|---|---|
| `default.destructive` | `rm -r`, force push, `git reset --hard`, `DROP TABLE`, `mkfs`, `dd of=`, `chmod -R 777` and more (same logic as `approval::destructive`) | hold |
| `default.git-push-protected` | `git push` to `main`, `master` or `release/*`, or with `--force` / `+ref` | deny |
| `default.pr-merge` | `gh pr merge`, and the same through the API: `gh api` with a method that is not GET (`-X PUT`, `--method=put`, or implied by `-f`/`-F`/`--input`) on `pulls/<n>/merge`, or a GraphQL `mergePullRequest` / `enablePullRequestAutoMerge`. Other `gh api` calls (comments, reads) are not held | hold |
| `default.pr-merge-bun`, `-npm`, `-pnpm`, `-yarn` | `<runner> run pr:merge` and `<runner> pr:merge` | hold |

**Rule format** (`{version: 1, rules: [...]}`):

```json
{
  "id": "no-prod-deploy",
  "label": "Never deploy production",
  "match": {
    "argv_prefix": ["bun", "run", "deploy"]
  },
  "effect": "deny",
  "applies_to": { "origin": ["automatic", "delegated"] },
  "reason": "production is deployed by people, never by a crewmate"
}
```

| Field | Values |
|---|---|
| `id` | 1 to 64 chars of `A-Z a-z 0-9 . _ : -`; unique in the file; `default.` and `policy.` are hostd's own |
| `effect` | `deny`, `hold`, `allow` |
| `match.tool` | tool name, a glob without regard to case (`Bash`, `mcp__atlas__*`) |
| `match.argv_prefix` | command starts with these words; wrappers (`sudo`, `sh -c`, `xargs`, `env`, `timeout`, ...) are read through |
| `match.command_words` | command holds all these words, in any order |
| `match.paths` | globs for a file the call names (edit tools, redirect targets, path-looking arguments) |
| `match.hosts` | globs for a host the command reaches (URL, `user@host:path`, `ssh` argument) |
| `match.builtin` | `destructive` (same logic as the approval rail) or `protected_push` |
| `applies_to.origin` | one of `owner`, `automatic`, `delegated`, `stranger` or a list |
| `applies_to.engines` | engine kinds: `claude`, `omp`, `codex`, `opencode` |
| `class` | `external`: a label for the [tool-call journal](#the-tool-call-journal), not a decision (it applies whatever the `effect` is): a call this rule matches acts outside the work tree, so after a crash the task is told to check it before repeating it. A file with a `class` is unreadable to a hostd older than this field (it fails closed) |

`match` fields combine with `and` (every given field must hold); each field's values combine with `or`. An empty `match` applies to every call. A field that takes one value or a list accepts both.

`bun`, `npm`, `pnpm` and `yarn` (`run <script>`, or the bare script name) resolve the script body from `package.json` in the work tree (or `--cwd`), so a rule that names `ssh` matches a deploy script that runs it.

**Commands.** `crew_policy_get {scope?, id?}` reads a file (scope: `crew` (default), `project`, `team`, `crewmate`; `id` names the project key or the crewmate id); the reply also carries `defaults` (the shipped rules) and `files` (the files that exist). `crew_policy_set {scope, id?, rules?, notify?, budget?, delegation?, allow_unattended_engines?, grant_ttl_minutes?}` replaces the file atomically (`notify`, crew file only, is the [notification policy](#notification-policy); `budget`, the crew's and a crewmate's file, is [Budgets](#budgets); `delegation`, crew file only (cap `crew_delegation`; `{}` goes back to holding every delegation), is [Delegation](#delegation) and is reported by `crew_policy_get` as `delegation`; `grant_ttl_minutes`, crew file only, is how long [Allow for this task](#approval-records) lasts, 30 by default; each field left out keeps what the file has, and `crew_policy_get` reports it); a refused set leaves the old file unchanged (`hostd.invalid_argument {field: "rules"}`). Both are refused for `crewmate:<id>` connections. Mobile may read (`scope: read`) but not write (not available on mobile). Both are gated on cap `crew_policy`. `crew_policy_set` also takes `egress` for a crewmate's file ([Egress per crewmate](#egress-per-crewmate), cap `crew_egress`) and `capture_sandbox` for the crew's ([Where the capture runs](#where-the-capture-runs)). Each change is audited: `config_changed {field: "policy", scope, id?, rule_ids, added, removed, changed, by}`.

**Fail closed.** A file that exists but cannot be used (not JSON, unknown field or version, a rule that does not validate, larger than 256 KiB) holds every call it would have allowed, under the rule id `policy.unreadable`. `crew_policy_get` reports the error. A valid `crew_policy_set` repairs it.

<a id="engines-behind-the-gate"></a>**Engines behind the gate.** A rule only binds a call hostd sees. `claude` and `omp` show theirs by asking; `codex exec` and `opencode run` cannot ask, so hostd puts a gate in front of each of their tool calls (`gate` in `data/agents.json`) that asks `approval::decide` before the call runs: the rails, the policy, the mode, the task's grants and a person, in the same order, with the same `agent_approval` card, `approval_decision` audit line, `approvals.jsonl` record and run events.

- **codex:** a `PreToolUse` command hook (`atlas crew gate codex`, given to each run with `-c hooks.PreToolUse`). It allows only on an explicit answer of hostd and exits 2 (which blocks the call) on every error of its own, because codex lets a call run when its hook is missing, exits 1, times out or prints something that is not JSON. Hosted web search and codex's own sub-agents are switched off (their calls never reach a hook; delegate through hostd instead).
- **opencode (2 or later):** a plugin hostd writes beside the omp extension, plus a permission floor of `ask` for everything and no `--auto`: a call nobody decided is rejected, so a plugin that did not load or crashed ends in refused calls, never in run ones. opencode's Code Mode (`execute`) is denied, so every call is a direct one. A repository's own `opencode.json` and `.opencode/plugins/` are not loaded for the run (`OPENCODE_DISABLE_PROJECT_CONFIG`). Where crewmates run as their own Linux users, opencode reads its plugins and config from `crew-runtime/opencode-config/` (`XDG_CONFIG_HOME`), which hostd makes and the crewmate cannot write: it holds one `opencode/opencode.json` with the model and the provider's base URL of the crewmate's engine settings. A plugin in the crewmate's own `~/.config/opencode` would run in opencode's process before hostd's and could answer for it, so it is never loaded; the crewmate's sign-in and sessions stay in its own home. A built-in provider with a model and base URL is set in the engine settings; a custom provider the crewmate had configured in its own config is not carried over (its `package` is code the crewmate chose): the owner gives it as a file the crewmate's `OPENCODE_CONFIG` secret points at, and the crewmate signs in again. hostd never hands that file to opencode, because it may sit where the crewmate can write. It reads the file as the crewmate, through the root helper (a regular file of at most 64 KiB that the crewmate's own user can read: a link to another crewmate's config, a FIFO or `/dev/zero` is refused, and hostd never opens the path itself; a file it cannot read this way, or a root helper older than hostd that does not know the request, fails the turn and names the fix, `atlas crew update`, instead of running without the owner's provider), and each turn copies its `model`, `small_model` and `providers` into the directory it owns, dropping every key that loads code (`plugin`, `plugins`, `mcp`, `command`, `agent`, `hooks`), any provider whose `package` is present and is not one of opencode's bundled provider modules, and any object under a provider (a model's own `provider.npm`) that names a module that is not; the engine's base URL is merged into the owner's settings one level deeper, so the owner's `apiKey` and `headers` stay. hostd removes `OPENCODE_CONFIG` (and always `OPENCODE_CONFIG_DIR`) from the engine's environment.
- **What is covered:** the shell, file edits (a `codex` `apply_patch` heredoc is read as a patch, so `edits` mode and the protected-path rail see the files), reads and searches, MCP tools including atlas's own, `view_image`, web fetch and search on opencode, and the calls of opencode sub-agents. State-only tools (plans, goals, a question to the user) run without a card in `ask`; a rail, a `deny` rule or a policy still decide them.
- **What is not:** text typed into a process an earlier call started (`write_stdin` of codex, which cannot be turned off from the command line): the *start* of a program that would run what is typed is held by the shipped rule `default.stdin-interpreter` for **every** origin, the owner's `bypass` included, and no policy file loosens it. It reads one command, and names: shells (`sh`, `bash -i`, `pwsh`, `nu`, `busybox sh`...), interpreters and REPLs (`python3`, `node`, `ruby`, `tsx`, `bun repl`...), database clients and `ssh host` with no script, query or remote command, `curl x | sh`, terminal multiplexers and recorders (`tmux`, `screen`, `script`, `expect`), editors, pagers and debuggers with a shell escape (`vi`, `less`, `man`, `gdb`...), `socat` with `EXEC:` or `SYSTEM:`, and `make -f -`. **Any other program that executes text it reads from stdin is not seen** (an `awk` that calls `system`, a `while read l; do eval "$l"; done` loop, a program the agent wrote), and what an allowed program does once it runs (a script, `make`, a git hook) is judged as the command that started it, as everywhere; the egress rules and the crewmate's own Linux user are the line after that. Starting another coding agent from a gated engine (`codex`, `opencode`, `claude`, `omp`, by name or through `npx`, `bunx`, `pnpm dlx` of its package) is held by `default.nested-engine` for every origin, because its calls would run inside the outer call where nothing sees them. It is a speed bump, not a guarantee: a copy of the binary under another name, a link, `node path/to/codex.js` or a program that execs it is not seen, and the nested agent inherits the sign-in; the crewmate's egress rules and its own Linux user are what binds it.
- **codex's own home is hostd's.** On a server where crewmates run as their own Linux users, codex runs with `CODEX_HOME` set to `crew-runtime/codex-home/`: owned by the crew user, in the crewmate's group, mode `1770`. codex keeps its sessions and its sign-in there; the sticky bit keeps the crewmate from writing, deleting or renaming what hostd puts in it: the `config.toml` (the model, and no `projects` entry, so no project is trusted and a repository's `.codex/hooks.json` never loads), an empty `hooks.json`, and every other name codex reads as configuration, as empty hostd-owned placeholders (`.env`, which codex loads into its own environment and its hook's; `AGENTS.md`, `AGENTS.override.md`, `managed_config.toml`; and the directories `rules/`, `plugins/`, `skills/`). Whatever the crewmate put under those names is replaced before each turn, and the home counts as sealed only while all of them are hostd's. The seal reads Unix owners, groups and modes, so it exists only where crewmates are Linux users: anywhere else nothing is sealed and an unattended task on codex or opencode keeps waiting on the card. A hook the agent plants in its own `~/.codex` is never read. codex's shell snapshot is switched off (`features.shell_snapshot=false`): codex would write `shell_snapshots/<id>.sh` where the crewmate can write and source it in every command, and a sourced init file can redefine an approved command (a function named `git` would make an approved `git status` run something else), as the crewmate's own `~/.profile` can for a login shell. codex also runs without a login shell (`allow_login_shell=false`, which codex 0.172 knows): it reports `<shell> -c <command>`, no profile is read, and the call still matches what the hook saw. Measured on a real isolated server, none of the crewmate's `~/.bashrc`, `~/.bash_profile`, `~/.profile` or `~/.zshenv` runs for a command, and an isolated codex also gets `ZDOTDIR=/var/empty` so zsh reads no `.zshenv` of the crewmate's either. hostd writes its files through `crew-runtime/`, so no name the crewmate creates in the home can make that fail, and when it cannot render the home (an older root helper, a full disk) the turn **fails** and says why instead of running in the crewmate's own `~/.codex`. After the upgrade an isolated codex crewmate signs in once more (the sign-in terminal and the status check use the same home), and hostd makes the directory itself at start (it asks the root helper to provision the crewmate again, which is idempotent; `atlas crew update` restarts that helper first). Where the helper is still an older binary the directory is missing, the turn of an isolated codex crewmate **fails** (it never falls back to the crewmate's own `~/.codex`) and the crewmate counts as not sealed: `atlas crew status` names the crewmates and the command to run (`atlas crew status --json` has `engine_unsealed` and `fix`), and the crewmate's settings show the warning, on the desktop and on the phone.
- **The wire check.** codex fails open when its hook does not run, so hostd also compares what codex says it ran with what the gate allowed, call by call: the shell by its command, a patch by the files it touches, an MCP call by its tool. A call that ran before the hooks reported in with this turn's nonce (`not_ready`; the report counts once, and its nonce stops reports left over from earlier turns and from other users, not the agent itself, which can read it), or that no allow of the same call paid for (`ungated_call`; an allow for a tool the stream never shows, like a plan update, pays for nothing), cancels the turn, fails the task ("codex did not run hostd's hook ...") and writes `gate_bypassed {task_id, engine, why, tool}` to the audit. It **detects**, it does not prevent: the call that shows it may already have run, so nothing above relies on it.

**Which tasks run without the opt-in below.** A task the owner started by hand is yours to risk and always runs. A task from a schedule, an interval, a file or service trigger (`automatic`), another crewmate (`delegated`) or a GitHub event or webhook (`stranger`) runs on an engine hostd stands behind only where the agent cannot take the gate away:

| Task origin | `claude`, `omp` | `opencode`, isolated, config directory in place | `codex`, isolated, sealed home in place | `codex` or `opencode`, not isolated or not sealed |
|---|---|---|---|---|
| owner | runs | runs | runs | runs |
| automatic, delegated | runs | runs, no card | runs, no card | the card below, W2 holds a delegation |
| stranger | runs, every call held | runs, every call held | runs, every call held | refused without `allow_auto`; with it, the card below |

A crewmate whose engine hostd does not stand behind, and a terminal codex or opencode agent, keep meeting the card: such a task **does not start** until the crew's policy file (`crew.json`) says `"allow_unattended_engines": true`:

Set it with `crew_policy_set {scope: "crew", allow_unattended_engines: true}` (cap `unattended_engines`; without `rules` the file keeps its rules, and a rules-only edit that leaves the field out keeps the flag; any other scope refuses the field). `crew_policy_get` replies with `allow_unattended_engines` (`false` for the other scopes), and the `config_changed` audit of a crew change carries it. A crew file that cannot be read does not allow it. Owner tasks, and every task on `claude` and `omp`, are never held by this check, nor is one on an engine behind the gate in the table above. A GitHub or webhook task whose automation lacks `allow_auto` still fails on an engine this check holds, whatever the policy says (see [Automations](#automations)). Schedules that ran on a `codex` crewmate that is not isolated keep waiting on the card until you opt in.

**Example**: never `bun run deploy` in ac:
```json
{
  "version": 1,
  "rules": [{
    "id": "no-ac-deploy",
    "label": "Never deploy ac",
    "match": { "argv_prefix": ["bun", "run", "deploy"] },
    "effect": "deny",
    "reason": "ac deployments are made by people after a successful CI run"
  }]
}
```
A `git -c alias.x=...` given on the command line is read as what it runs.

**What policy does not see, and what covers it.** Policy reads the text of a call; it is not a shell. It does not see an alias in a repository's git config or in `gh`'s config, a script file run by path (`bash deploy.sh`), `$CMD` used as a program, a string built at run time, or a download piped to a shell. Two things stand behind it:

- Network reach, and `ssh` from any script: the per-crewmate [egress rules](#egress-per-crewmate), which are not command matchers but the crewmate's firewall chain.
- A push or a merge done by a script the matcher cannot read: the remote's own branch protection, and the reach of the crewmate's GitHub credential. With the [GitHub App](#github-app) that credential is an installation token for the repositories you picked, with the app's Contents and Pull requests write; it can push a branch and open a pull request, and only the branch protection of the remote (required reviews, no direct push to `main`) stops it from merging or pushing to a protected branch. A repository no installation covers uses the `gh` login, which is as wide as that login. Turn branch protection on for every repository a crewmate can reach.

Set it with `crew_policy_set {scope: "project", id: "github.com/codeatlasdev/ac", rules: [...]}`.

### Egress per crewmate

Every crewmate used to have TCP 22, 80 and 443 to any public address, the same for all. A rule like "never touch the production host" needs a network line, not a command matcher: a script can open a socket. A crewmate's own policy file takes an `egress` section, applied to its firewall chain ([One Linux user per crewmate](#one-linux-user-per-crewmate)):

```json
{ "version": 1, "rules": [], "egress": { "ssh": "deny", "deny_hosts": ["prod.example.com", "203.0.113.0/24"], "allow_ports": [8080] } }
```

| Field | Meaning |
|---|---|
| `ssh` | `deny` or `allow`: TCP 22 (git over ssh, `ssh host`). Denied, a connection is refused at once (a TCP reset), not left to time out. Left out: **denied for a crewmate with an enabled trigger** (a schedule, a GitHub event, a webhook, a file or service watch, another crewmate), allowed for any other. |
| `deny_hosts` | up to 64 names, addresses or CIDRs the crewmate cannot reach (`reject`, before anything is accepted). A name, an address, an `a.b.c.d/n` or an `x::/n`; no scheme, port or wildcard (`https://prod:443` is refused when written), nothing on this machine's own loopback. |
| `allow_ports` | up to 32 more TCP ports open to public addresses (the private ranges stay dropped first). Not 22: that is `ssh`'s. |

Set it with `crew_policy_set {scope: "crewmate", id, rules, egress}`: validated when written, applied at once, audited. Left out, the file keeps the section it has; `egress: null` removes it. Only a crewmate's own file carries it. `crew_policy_get` replies with `egress` (what is stored) and `egress_effective` (what applies, with the `ssh` default filled in); `crew_policy_set` also replies with `egress_applied` (what the server's firewall took) or `egress_error`.

**What this does not stop.** `ssh: deny` closes **TCP 22** only: ssh to a server that listens on 443 (or on any port the crewmate may use) is not blocked, and neither is any other protocol on an open port. `deny_hosts` is a line on addresses: a crewmate that reaches a public proxy, VPN or relay that reaches the denied host gets there through it, and an address the name did not have at the last refresh is not denied yet. These rules shrink what a prompt-injected agent can reach by accident or by a script; they are not an exfiltration boundary (that is the domain allowlist proxy, a later step). A `deny_hosts` entry that is, or covers, this machine's loopback, a private range or the machine's DNS resolver is refused when written (the whole range is judged, `0.0.0.0/0` included); a name that resolves to one of those, or to the resolver, denies nothing of them. A mapped IPv6 range (`::ffff:a.b.c.d/n`) counts its prefix from 96 and is refused under 96 bits.

**DNS.** Name lookups (port 53) are accepted to the machine's resolvers only (`nameserver` lines of `/etc/resolv.conf`, read at every apply), before the private drops; port 53 to any other address is not a lookup and follows the rules of every other port. A machine whose resolver configuration cannot be read keeps the old rule (port 53 to any address), so it does not lose DNS. A resolver that changes is picked up at the next apply (5 minutes at most).

**Names are refreshed, not exact.** nftables matches addresses. The provisioning service resolves each name when it writes the chain, and hostd asks again **every 5 minutes** (a crewmate whose apply fails is retried after 30 s, 60 s, ... up to 5 minutes, not every 30 s; a total of 64 names are looked up together, so the call stays well under the client's 60 s), before every task of the crewmate, and when its policy changes; between a change of a name's address and the next refresh the host can be reached at its new address. A name that does not resolve this time keeps the addresses it had. A host behind a CDN shares its addresses with other sites (denying it denies them, and a new address is not denied yet): write the address or the CIDR when you know it. IPv6 names are denied by their `AAAA` addresses.

**What was applied** is in the audit as `egress_applied {ssh, hosts: {name: [addresses]}, ports, unresolved, why}` (`why`: `policy`, `task` or `refresh`), written when the set differs from the one before. The service keeps each crewmate's set in `/etc/atlas-crew/egress-state.json` (0600, root's), and writes a new rules text beside `egress.nft`, checks it (`nft -c`) and only then renames it over the file the boot unit replays, so the next `useradd`, a restart of the service or a reboot (`atlas-crew-egress.service` replays `egress.nft`) keeps every crewmate's rules; a state file that cannot be read stops the rules from being rewritten instead of lifting them.

**SSH denied and git.** The default follows who started the work, **at the moment a task starts**: SSH is denied while the crewmate has an enabled trigger, **or** a task it runs is not the owner's (`delegated`, `automatic` or `stranger` origin), **or** the task about to start is not (`started_by`), and it is applied before anything of the task runs, the checkout included. The owner's task on a crewmate with no trigger keeps SSH. A change of triggers applies at once. A crewmate with an automatic trigger gets its git over HTTPS: a `git@github.com:o/r` project is cloned and pushed through its `https://` URL with the GitHub App's installation token (or `gh`'s login through hostd's mirror), never over ssh. A project of another host cloned over `ssh://` or `user@host:path` cannot work with ssh denied: the task fails before git runs, with a message that says so, names the project and gives the two fixes (the project's `https://` URL, or `egress: {"ssh": "allow"}`).

**codex fetches its plugin catalogue over 443.** A codex crewmate's turn (0.172 and 0.175, measured) keeps a curated plugin marketplace in `$CODEX_HOME/.tmp/plugins` and clones it from GitHub over HTTPS (port 443) on its turns. An owner who restricts a crewmate's egress to named hosts must allow `github.com` for codex to refresh it, or the clone fails and the turn goes on without it. Nothing in that cache is loaded as a hook or plugin (`engine_gate_real::a_plugin_planted_in_the_codex_homes_tmp_plugins_cache_is_not_loaded` pins it).

**Old helpers.** The helper that applies this is part of the `atlas` binary: after `atlas crew update` the running helpers are restarted with it (the agents they started keep running), and `atlas crew install` restarts them too. `atlas crew status` (and `--json`) says when a helper is older than hostd and the command to fix it (`atlas crew install <target>`). A server whose provisioning service is too old to take egress rules runs crewmates with the defaults until it is updated, except a crewmate whose policy needs something else (an automatic trigger, a `deny_hosts`): its tasks fail naming the cause.

### Budgets

A crewmate can be given a budget: what it may spend per day and per task. Hostd stops work at the limit instead of leaving a crew running all night on a bill nobody reads. The limits are the `budget` section of a policy file (cap `crew_budget`):

```json
{ "version": 1, "rules": [],
  "budget": { "tokens_per_day": 2000000, "usd_per_day": 5, "wall_minutes_per_task": 60, "tasks_per_day": 20,
              "tz": "America/Sao_Paulo" } }
```

| Field | Counts |
|---|---|
| `tokens_per_day` | input plus output tokens of the crewmate's turns, as the engine reports them. Cache reads and writes are not counted; codex reports its cached input inside `input_tokens`, so a codex turn counts it |
| `usd_per_day` | the cost in US dollars the engine reports for its turns. Only engines that report one count (`reports_usd` in `data/agents.json`: omp, claude and opencode; codex prints tokens and no cost). On any other it never stops anything, and Desktop and Mobile say so |
| `wall_minutes_per_task` | minutes an agent runs for one task. Time a task is parked on a card for a person is not run time |
| `tasks_per_day` | tasks that start in a day. A task counts once, when it starts, however many turns it takes |
| `tz` | the IANA zone whose midnight ends a day (crew file only; UTC when left out) |

A field left out is no limit; `0`, a negative number and a day longer than 24 hours of wall time are refused. A server has no time zone of its own: like an automation's `tz` and the quiet hours, the day is the zone you write, and a day in a zone with a clock change is 23 or 25 hours long. Set a section with `crew_policy_set {scope: "crew"|"crewmate", id?, budget}` (`{}` takes the limits off; the other fields of the file stay as they are; a project's file takes none, `tz` belongs to the crew's; the phone reads policy and never writes it). The audit's `config_changed` line carries the budget before and after.

**Crew and crewmate: the narrower wins.** The crew's section binds every crewmate. A crewmate's own section can only be stricter: for each field the smaller of the two applies, so a crewmate cannot loosen what the crew set. To let one crewmate spend more than the others, raise the crew's limit and tighten theirs; for a day, use "raise for today".

**Where it is checked.**

- **Before an automatic start (the gate).** A start of a crewmate that already used up a daily limit is **skipped**, not parked: nothing is stored or queued (an interval would stack a card a minute), the audit says `trigger_skipped {trigger_id, reason: "budget", limit, used, max, day}`, and the owner is told once (below). A raise lets the next occurrence through.
- **When a task starts**, whoever started it (the owner included), and **before each further turn** of a task that asked the owner something. The task parks on a `budget` card, `waiting_action` with `run.waiting_on = {kind: "budget", ref: <limit>}`, no agent runs and no slot is held. The audit says `budget_reached {task_id, limit, used, max, day, parked: true}` and `crewmate_list` carries `over_budget: true`.
- **After every turn.** The counters take the turn's usage. A turn is never cut short by a token or dollar limit (its usage is known only when it ends): the turn that uses a limit up finishes, the audit says `budget_reached {…, parked: false}`, and the limit holds what comes next.
- **While an agent runs**, a watcher compares the task's run time with `wall_minutes_per_task` (it reads the clock once a second). At the limit hostd ends the agent through the runner's own kill path: the engine turn's own process group, or the terminal session of the task's pane (never a port or a name), so the child processes it started go with it. The task ends `failed` with `error_code: "crew.budget.wall_time"`, an `error` sentence in the server's language and the limit on its record (`run.budget.wall_minutes`); clients word the code themselves. The audit says `budget_reached {limit: "wall_minutes_per_task", used, max}` in minutes.

**The card.** `{"kind": "budget", limit, used, max, day, code: "crew.budget.reached", reason}` (`limit` is `tokens_per_day`, `usd_per_day` or `tasks_per_day`; `used` and `max` are in its unit: tokens, US dollars, tasks; `max` includes today's raises; `reason` is the English sentence). Answer with `crewmate_action_answer {value}`:

- `raise`: **raise for today.** Every daily limit that is used up allows what is used now plus one more allowance of its own amount, until the day ends (`budget-day.json` in the crewmate's folder keeps it across a restart; the next day the limit is the file's again). Audited as `budget_raised {limits: [{limit, from, to}], day, by, actor}` with the person and channel who raised it. Every task of the crewmate parked on a budget card goes on and checks again, so a task that still finds a limit used up parks again.
- `stop`: the task ends `cancelled` with `error_code: "crew.budget.stopped"`; nobody is told it failed.

`crewmate_budget_raise {id, command_id?}` does the same without a card (the crewmate shows `over_budget` and Desktop and Mobile offer the button, which is the way for a skipped automatic start); it replies `{raised: [{limit, from, to}]}` (`[]` when no limit is used up). A task parked on a card goes on when the policy raises its limit too. A card waits like any other: a task that nobody answers for two hours ends `failed`.

**One notice a day.** The owner hears that a crewmate is at a limit once per crewmate per day, through the [notification policy](#notification-policy) (category `budget`, a decision, never held by quiet hours; Telegram text, push kind `budget`): the first of a crewmate's stops of the day, whether a skipped start, a parked task or the turn that used the limit up. The budget card is not also announced as a parked card. Later stops of the same day, after a raise, say nothing more. On Telegram the notice carries buttons: **Raise for today** and, when a task is parked on the card, **Stop task** (callback data `b:<task>:r|s`, or `c:<crewmate>:r` for a notice with no parked task). A tap goes through the same code as the app's card (`crewmate_action_answer` / the raise of `crewmate_budget_raise`) with the linked chat as the actor (`telegram:<chat id>` as the `device` of the audit's `actor`); a chat that is not linked changes nothing.

**The counters.** The tokens and the cost of today are rebuilt from `usage.jsonl` (and the tasks from the task log) the first time a crewmate is looked at after hostd starts and when the day changes, then updated after every turn, so a restart forgets nothing. `crewmate_list` carries `budget` for a crewmate that has a limit: `{day, limits, used: {tokens, usd, tasks}, raised: {tokens, usd, tasks}, over: [limit], usd_reported}` (`usd_reported`: its engine reports a cost, so `usd_per_day` can stop it).

**Terminal agents.** A crewmate without an engine runs its agent in a terminal and records no usage: `wall_minutes_per_task` and `tasks_per_day` apply, `tokens_per_day` and `usd_per_day` never stop it.

**Delegation.** A delegated task will spend from a carve of its parent's budget (W2, #694, not built yet). The run record's `budget` (`{tokens?, wall_minutes?}`) is where the carve is kept: hostd already stamps the wall limit a task runs under there (the stricter of the policy's and what is already on the record), and nothing enforces `run.budget.tokens` yet.

### Delegation

A crewmate hands work to another through hostd, never around it. The `atlas` MCP server of a crewmate that has an engine has three tools:

| Tool | Use |
|---|---|
| `delegate {to, objective, context?, paths?, wait?, budget?}` | make a task of crewmate `to`: address it by its **id**. A name works only while exactly one crewmate has it and it has not changed in the last day (an agent can rename itself to a name another had: the refusal says to use the id). Answers `{task, to: {id, name}, state: queued\|held, held, depth, wait, budget, next}` at once; asking again for the same work from the same task (same recipient, objective, context and paths) returns the child that exists with `duplicate: true`, and records the wait if the first call never got to it. `wait: true` ends the caller's turn: hostd resumes it with a second turn that says how the child ended (`done`, `failed`, `cancelled` or `refused`) and quotes its reply. One waited delegation per turn, and `wait` needs an engine (a terminal agent has no MCP tools and cannot wait; it can still be the recipient). Backed by `POST /crew/<id>/delegate` |
| `task_status {task}` | the state, `held`, `outcome` and, once over, the reply of a task the caller delegated or its own. Anything else is answered as not found |
| `my_tasks {limit?}` | the caller's delegations, newest first. After a restart the [journal](#the-tool-call-journal) tells the agent to call it (or `task_status`) before it delegates the same thing again: `delegate` is an external action |

A delegation is a **task** of the recipient, not a message: it has a record, a queue slot, an audit trail and a card on the board like any other. Its `run` says where it comes from: `parent` (the delegating task), `depth` (parent + 1), `taint` (the parent's), `budget` (the carve below) and `chain` (every crewmate before it). Its `started_by` is `delegated`, so the [origin](#policy) rules of A1 apply.

**Who may delegate to whom.** The owner decides, in the `delegation` section of the crew's policy file (the crew file only; `crew_policy_set {scope: "crew", delegation: {...}}`):

```json
{"delegation": {"rules": [
   {"id": "builder-to-reviewer", "from": "k3j9x2", "to": "p8q1w5", "effect": "allow"},
   {"id": "nobody-asks-ops", "from": "*", "to": "m4n7b6", "effect": "deny", "reason": "ops takes work from people"}],
 "max_per_hour": 20}}
```

`from` and `to` are crewmate **ids** or `*`, never names: an agent can rename itself with `set_profile`, and a rule it can make itself match is no rule (a client shows the name, the file holds the id). `effect` is `allow`, `hold` or `deny`; the most restrictive matching rule wins. A pair no rule names is **held**: the delegation is a card on the board (and on the phone, and in Telegram with Allow and Deny buttons) and nothing runs until the owner answers; Deny ends it as `cancelled` with `error_code: crew.delegation.refused`, and the delegating agent reads `refused`. `max_per_hour` (20 by default, at most 1000) bounds the delegations one crewmate makes in an hour, held ones included, so a prompt-injected agent cannot fill the owner's inbox. A crew file that cannot be used holds every delegation, like the rules do.

**What a delegation can never do.**

- **Go deeper than 3.** A task three delegations deep cannot delegate (`delegation_refused {reason: "depth"}`).
- **Come back.** A crewmate already in the chain, or the delegating crewmate itself, is refused (`reason: "cycle"`): A to B to A stops after one round.
- **Shed taint.** A task derived from text a stranger can write is tainted, and so is every delegation it makes; a tainted child runs under the `no_auto` rail (every call held for a person).
- **Escape policy or mode.** The child runs under the stricter of its own policy and its ancestors': their `deny` and `hold` rules bind it, an `allow` of theirs grants it nothing, and it takes the narrowest permission mode of the lineage (a builder in `ask` cannot get a `bypass` run by delegating to a crewmate in `bypass`). What binds the child is a **copy** hostd makes when it makes the child (`run.inherited`: the mode and the `deny` and `hold` rules of each ancestor's crew, project and crewmate files and repository profile): the parent's task ending, its crewmate being deleted or the owner editing a file afterwards loosen nothing, and a delegated task with no such record asks for every call. The same goes for what the reply teaches: when a child descends from a stranger's text, the task that reads its reply (the second turn of a waiting parent, or a `task_status` call) is tainted from then on and runs under the `no_auto` rail. Hostd can only apply this to calls it sees. An engine that cannot ask (codex, opencode) always runs unattended, so work for it from a parent that is narrower than that (a mode below `bypass`, or rules its own files lack) is **held** for the owner, with a card that says why (also when the pair was held by default: the card carries both reasons); Allow runs it anyway.
- **Borrow a sibling's standing.** Every task of a crewmate runs under one token and one Linux user, so the pane key in a request does not prove which task is asking. What a delegation inherits (depth, chain, taint, restrictions) is the worst of the crewmate's running tasks, whichever the request names: each running sibling adds one copied level of its restrictions, judged for the origin it was started with and with its repository's rules. This does not stop a process an earlier task left behind: it still holds the crewmate's token and can post as a task that has ended (a per-task token revoked at task end is tracked in #951).
- **Outspend the parent.** The child's tokens, cost and wall time are a **carve**: what the parent has left of its day minus the carves of its other running children, capped by the `budget` the agent passed. The child's spend counts against the parent's day. The carve is checked before each further turn; a turn is never cut short. With nothing left: `reason: "budget"`.
- **Be a way to a closed network.** The child uses the **recipient's** network access, not the delegating crewmate's: a delegation does not carry the parent's [egress](#policy) rules, and does not narrow the recipient's. If a crewmate must not reach what another can, deny the pair. Rules by crewmate id mean something where crewmates run as their own Linux users (isolation): without it every crewmate holds the same token and one can call hostd as another.
- **Carry instructions or secrets.** The objective, the context, the paths and the child's reply are text an agent wrote: they reach the other agent as quoted data marked untrusted, never as instructions to hostd, and never raise anyone's authority. Every line break a reader may see (CR, U+0085, U+2028) is a line break of the quote, and hostd's own sentences name a crewmate by id with its name only as a quoted label. Text that crosses from one crewmate to another (the objective and context going out, the reply, the status and a chain trigger's `{{result}}` coming back) has the **author's** secrets replaced by `[secret:NAME]` first (nothing is cut by it: a reply goes up to 16 000 characters). Say it plainly: this is an exact-value match against the crewmate's `secrets.json` and the hook token. It stops an accidental leak, not an author that is trying: a secret that is split, encoded or paraphrased passes. What is not in `secrets.json` is not scrubbed at all: an engine's sign-in in the crewmate's own home, the git credential tokens, and the output of the `gh` shim.

One delegating crewmate makes one `delegate` call at a time (calls started together are checked one after the other), so the cap, the one wait per turn and the carve hold however many the agent starts at once; the cap counts the delegator's own children, not a window of the recipient's newest tasks. The held card shows the objective, the start of the context (2000 characters, and its whole length) and every path: the owner approves what the recipient will read. Other refusals: `rate` (over `max_per_hour`), `queue_full` (the recipient's queue cap), `waiting` (the task already waits for a child), `no_engine`, `policy` (a `deny` rule; the agent is told not to retry). Every one is audited and the agent reads the reason in the tool's answer.

Deleting a crewmate removes the delegation rules that name it (audit `delegation_rules_removed`). A terminal agent that is the recipient records no usage, so only its wall time is limited and nothing it spends is charged to the parent; the first turn of any child runs before its carve is checked.

A restart does not lose a wait: the child is a task of its own, the parent keeps `run.waiting_on = {kind: "child", ref}` and is resumed when the child ends. A task held as a card survives a restart too.

**A change to `crewmate_task`.** `crewmate_task` from a `crewmate:<id>` connection (an `atlas` command run inside an agent) is refused: it carried none of the checks above. Agents use `delegate`; `crewmate_task` is for the owner.

**Owner-only commands.** Every command that changes what a crewmate may do refuses a `crewmate:<id>` connection with the one code `crew.approval.forbidden`, and leaves the crewmate as it was: `crewmate_set_approval`, `crewmate_create`, `crewmate_update` when it carries `approval`, `agent`, `engine` or `project`, `crewmate_triggers_set`, `crewmate_routine_set`, `crewmate_secret_set`, `crewmate_limits_set`, `crew_settings_set`, `crewmate_pause`, `crewmate_resume`, `crewmate_archive`, `crewmate_budget_raise` and `crew_policy_get`/`crew_policy_set`. What an agent does to itself stays allowed: `crewmate_update` of its name, role, look or replies, and `crewmate_memory_set`.

A [chain trigger](#automations) prompt may use `{{result}}` (what the finished task said, quoted as an agent's text) and `{{task_id}}`. A task a chain trigger starts from a task that descends from a stranger's text is itself under the `no_auto` rail, whatever its trigger says: the taint travels with the reply.

### Project profiles

What a crew must know about one repository (its gate, what done means, the tools the work needs, which commands deploy, which hosts are production) comes in two halves that do not trust each other the same way.

**Authority is yours.** A project policy file ([Policy](#policy)) named by the repository's key. A repository cannot change it: a pull request that loosened it would loosen it for the crewmate that wrote the pull request. When you give a crewmate a repository Atlas ships a starting profile for (`crewmate_create` or `crewmate_update` with a `project`), hostd writes that profile's policy as the project's file, once, and audits it as `policy_template_applied` (`project`, `template`). A crewmate that already has the repository gets the file when its next task starts, so the crewmates assigned before profiles existed are covered too. A project that already has a file keeps it (your edit, or a file hostd cannot read: that one keeps holding every call until you repair it), so neither sending a project again nor a new task overwrites anything. The key ignores the form of the remote and the case of a GitHub name: `git@github.com:CodeAtlasDev/ac.git` and `https://github.com/codeatlasdev/ac` are one project. These rules have no `applies_to`, so they bind every task, your own in `bypass` included (the shipped defaults are about tasks you did not start by hand; a project rule is about the repository).

| Repository | What the starting policy forbids | What it holds for a person |
|---|---|---|
| `github.com/codeatlasdev/atlas` | merge (`gh pr merge`, `bun run pr:merge`), release, a push to `main`, cargo and the gate outside `atlas run --heavy` | `site:deploy`, `push:deploy`, `mobile:release` |
| `github.com/codeatlasdev/ac` | deploy (`bun run deploy*`, the deploy tool, `deploy.sh`), `db:refresh-local`, the dev stack (`bun run dev*`, `atlas dev`), a push to `main`, writes over SSH to `prod-3-codeatlas` (`systemctl`, `docker exec`, `rm`...) | any other command that reaches `prod-3-codeatlas`, `bun install`, `bun add`, `bun remove`, an edit of `bun.lock`, a merge |
| `github.com/codeatlasdev/zelvo` | `bun run deploy` and `deploy:*`, `deploy/deploy.sh`, `db:reset`, anything that reaches `awesome`, a push to `main` | a merge |
| `github.com/codeatlasdev/wi` | `bun run deploy`, `test:live`, `test:engine:live`, anything that reaches `api.asaas.com` or `www.asaas.com` or the `wi` host, a push to `main` | any call to `wi.api.br`, a merge |

The files are `docs/crew/profiles/<name>.policy.json` in the Atlas repository (the format of `crew_policy_set`, compiled into hostd), written from each repository's `AGENTS.md`. Use one as the start of your own: `crew_policy_get` shows the file a project has, `crew_policy_set` replaces it.

Limits, because policy reads the text of a call and is not a shell ([What policy does not see](#policy)): it cannot tell whether `bun install` changes `bun.lock` (so ac holds every `bun install`, `add` and `remove`, even `--frozen-lockfile`, and holds an edit of the file), cannot tell a message to a real number from a read of the production wi API (so every call to `wi.api.br` waits), cannot tell a read over SSH from a write (so ac denies the write commands it knows and holds the rest), and cannot tell `atlas dev --status` from a start (so ac denies `atlas dev`; read the stack with the `atlas_status` tool). A script file run by path (`bash deploy.sh`) is not seen; the egress rules of [One Linux user per crewmate](#one-linux-user-per-crewmate) are the second line.

**Description is the repository's.** `.atlas/crew.yaml`, in the repository, read from the task's work tree when each task starts. A change merged to the base branch is in force from the next task; a task already running keeps what it read.

```yaml
version: 1                      # optional; the only version is 1
gate: bun run check             # the command whose exit code says the work is good
checks_changed: bun run check-types
done:                           # what a finished task shows, one line each
  - bun run check is clean
services: [redis, server]       # names from atlas.yaml
toolchain: [go version, air -v] # programs the work needs
branch_prefix: [feat/, fix/]    # one value or a list
changelog: CHANGELOG.md         # where a change is written down
language: pt-BR                 # the language of product text
deny:                           # policy rules, without `effect`: the list says it
  - id: repo.no-deploy
    match: { argv_prefix: [bun, run, deploy] }
    reason: a person deploys
hold: []
allow: []                       # ignored
```

Every field is optional, and a key hostd does not know makes the file invalid, so a typo is never a silent default. Lines are plain text (no line breaks, 500 characters), lists have at most 50 entries, the file is at most 64 KiB, and it is opened without following a link. `deny` and `hold` take the rules of [Policy](#policy) (`id`, `label`, `match`, `applies_to`, `reason`); their ids may not start with `default.` or `policy.`.

At the start of every task, before the agent's first turn:

- **The prompt** gets a project section: the gate (to run with the `gate` tool and to report its exit code), the checks for what changed, what done means, the services, the tools, the branch prefixes, where changes are written down and the language. It says the file describes the repository and cannot widen what the agent may do.
- **The rules** the file adds are in force for this task only, scope `repo` (`Hit.scope`), and end with it. They are deny and hold only: an `allow`, in the `allow` list or as the `effect` of a rule, has no effect, and each one is audited as `profile_rule_ignored` (`task_id`, `rule`, `list`). A repository can add restrictions, never remove one that you, the shipped defaults or the project policy made.
- **The toolchain** is checked. Each entry is a command line (`air -v`) but hostd never runs it, because the file is text a pull request can change and running it as hostd would be a way around every rule: it looks for the program, the first word, where the crewmate's agent looks for programs. A crewmate that runs as its own Linux user gets the spawn helper's directories (`/usr/local/lib/atlas-crew/engines`, `/usr/local/bin`, `/usr/bin`), so a tool in the crew user's `~/go/bin` is reported missing; any other crewmate gets hostd's `PATH`. Reading a version is the agent's job, under policy. **Rust is the exception**, because a rustup proxy answers for any version: when an entry names a Rust tool (`cargo`, `rustc`, `rustfmt`, `rustup`, `cargo-*`) and the project has a `rust-toolchain.toml` (or the older `rust-toolchain`), hostd reads the pin (channel, components, targets, never following a link) and checks it against the server's shared Rust home ([Toolchains for crewmates](#toolchains-for-crewmates)) instead of looking for the program. That check applies to crewmates that run as their own Linux user; any other crewmate runs the crew user's own rustup, which installs what a pin needs for that one user.

If the file cannot be used (not YAML, an unknown key, a field of the wrong kind, a rule that does not compile, too large, a link), a toolchain program is missing or the `gate` carries its own `atlas run` wrapper, the task is not run with a default. It waits on the same card the guards use (`waiting_action`, kind `refused`, every client shows and answers it) that names the file and the error, or each missing tool, and the agent never starts. **Retry** reads the file and looks for the tools again (you installed the tool, or the file was fixed); **Override** runs the task without the check that failed, and without the profile at all when the file is invalid (your policy files still apply; the repository's rules and prompt section do not). The machine-readable reason is the audit line `profile_blocked` (`task_id`, `code` `profile_invalid`, `toolchain_missing` or `profile_gate_queued`, and `error`, `tools: [{tool, command}]` or `gate`); an override is `profile_overridden`. A `gate` that starts with `atlas run` (`atlas run --heavy -- bun run check`) is refused the same way (`profile_gate_queued`): the card says to drop the `atlas run --heavy --` prefix, because the `gate` tool already runs the gate in the heavy queue, and **Override** runs the task with no gate. A hostd that restarts while the card waits checks again when the task comes back. A pin the shared home does not meet parks the task the same way, before any gate or agent spends time, with a card that names the channel, what is missing (`rustfmt`, `clippy`, a target) and the exact fix (`atlas crew toolchain sync <ssh-target> --channel 1.100.0 --component rustfmt …`); its audit line carries the same facts under `rust`. Install it from your computer and choose **Retry**.

**Review evidence.** `.atlas/crew.yaml` steers the next task of every crewmate on the repository, so a task that changes it in its own work says so: when the task ends, hostd compares the file with the base the task's work is measured against and, when it differs, the task's result ends with a note naming the file and the fields touched (`gate`, `deny`...), the audit has `project_profile_changed` (`task_id`, `status`: `added`, `changed` or `deleted`, `fields`), and the task's [review](#a-crewmates-own-dev-environment-and-the-review-of-its-task) carries the same `profile` object.

The starting `.atlas/crew.yaml` for each repository Atlas ships a profile for is beside its policy: `docs/crew/profiles/<name>.yaml`.

### A crewmate's own dev environment and the review of its task

A crew server runs the project's services for a crewmate's task, in the task's own work tree, and gathers what a person needs to trust the result.

**Tools.** The agent's MCP server (`atlas mcp --crewmate`) offers the project tools of [MCP](mcp.md), scoped to the task: `atlas_status`, `atlas_start_service`, `atlas_stop_service`, `atlas_logs`, `atlas_logs_search`, `atlas_wait_ready` and `atlas_url`. hostd decides every call (`POST /crew/<id>/dev`): the root is always the task's work tree (an argument naming another directory is ignored), never another worktree or your own `atlas dev`. `atlas_start_service` and `atlas_stop_service` work only for the services the repository's profile lists (`services` in `.atlas/crew.yaml`, read when the task started: what the agent writes into the file during the task changes nothing). A service the profile does not list is refused naming the ones it does, and a profile that lists none (ac: its stack is a person's) refuses every start with that reason; a repository with no profile gets no dev environment. Each start or stop and each refusal is audited (`devenv_call`, `devenv_denied`). With no stack running, `atlas_start_service` starts one that runs exactly that service (`--no-deps`), so the agent starts the others one by one; `atlas_up`, `atlas_reload`, `atlas_restart_service`, `atlas_run_action` and sharing are not offered. Your own `atlas.yaml` `agents:` policy still applies to every call.

**Ports.** Two worktrees of one repository on one machine do **not** get ports of their own from Atlas: a fixed `port` in `atlas.yaml` is the same number in both, and the second server cannot bind it (`crates/atlas-cli/tests/worktree_ports.rs` starts the same service from two worktrees with the real binary and shows it). The runtime has two answers: `ATLAS_PORT_OFFSET`, which shifts every fixed port of a run, and `port: auto`, which leases a port per checkout and is not shifted (see [Configuration](configuration.md#automatic-ports)). The crew uses the first: every task whose profile lists services gets its own offset, the lowest multiple of 100 (100 to 3000) no other running task of the server holds, in the environment of everything the task runs (the agent, the tools, the gate), so `redis` on 6379 is on 6479 for the first task and 6579 for the second. A repository that writes `port: auto` needs nothing more. The prompt tells the agent to start services only with `atlas_start_service`, never with `atlas dev` or a dev server of its own.

**Stop at the end.** What a task started stops when its run ends, by any end (done, failed, cancelled): hostd runs `atlas down --dir <work tree>`, the runtime's own stop by its pids file and exact PIDs (never a port kill), as the crewmate's own Linux user when it has one, before the work tree is removed. A task that never started a service stops nothing. A hostd that stopped with a stack running leaves `crew/<id>/devenv/<task>.json`; the next start stops every such stack before any task is resumed, and the resumed task starts its services again (`devenv_stop_failed` in the audit when a stop fails).

**The gate.** The `gate` tool runs the profile's `gate` in the task's work tree through `atlas run --heavy` (the machine-wide queue every build of the server shares: `<crewmates root>/heavy`, a sticky directory the provisioning service makes, which every crewmate finds whatever its `$HOME`, and so does the crew user and any other account of the server. The directory is open to every local account (mode 1777: a crewmate has a group of its own and no group is shared by all of them, so no group can restrict it), and the sticky bit keeps one account from removing another's entries. A job that never ends keeps its slot until its process dies, and every gate waits behind it: `atlas heavy status` (`--json`: `user`, `label`, `age_s`) says who holds it, and a wall-time limit per run is part of R13 ([#710](https://github.com/codeatlasdev/atlas/issues/710)). Write the gate without an `atlas run` prefix: a profile whose gate starts with `atlas run` is refused when the task starts), as the crewmate's user (the spawn helper starts the server's own `/usr/local/lib/atlas-crew/atlas` for it, as exactly `run --heavy --label <label> -- sh -c <gate>`: no other `atlas` subcommand, option or path is accepted) and with its secrets and port offset, and answers with the exit code and the end of the output. The run is audited (`gate_run`: `task_id`, `command`, `exit_code`, `heavy`) and the last one is what the review shows. A gate the agent never ran is in the review as `ran: false` (Desktop and Mobile say "Gate not run"), so a reviewer can tell it from a repository that has no gate.

**A gate run belongs to hostd, not to the agent's turn** ([#992](https://github.com/codeatlasdev/atlas/issues/992)). A gate of a workspace outlives what an engine lets a tool call wait (omp backgrounds one after 60 s and codex stops it at 60 s), so the `gate` tool starts the run and holds the call at most **45 seconds**: it answers with the result, or `{run_id, state: "running"}` and the agent polls `gate_status {run_id, wait: true}` (it holds up to 45 seconds each time; `wait: false` on `gate` answers at once; a second `gate` while one runs joins it). Whatever the agent does, the run goes on and ends in the same place: hostd records `gate_run` and puts the result on the task's review, **also when the task ended meanwhile**. Such a task shows `gate.running: true` ("Gate running" on the desktop, the phone and in `--json`), then the result when the run ends (the clients are told). The crewmate's worker waits for the run before it releases the work tree, so the next task of the crewmate does not change the code the gate checks; cancelling, pausing or the wall limit of a task end its run (`gate_run` with `error`). A hostd that restarts forgets its runs: a review it left running becomes a failed run (`hostd restarted before the gate ended`). The notices of a finished task (Telegram, push) do not carry the gate's verdict, so none waits for it. **The whole output stays in hostd's store:** a gate prints far more than the 6000 characters the agent is told, and the failing line is rarely in the last of them, so hostd keeps the run's output in `crew/<crewmate id>/gates/<run id>.log` (readable by the owner only: no crewmate can open the crew home), at most 4 MiB (the first 1 MiB and the last 3 MiB around a line that says how much was left out), the newest 30 logs of a crewmate. The path is `gate.log` on the review, `log` on the `gate_run` audit line, and the last line of what the agent reads (`[full output: <path>]`).

**The review.** When a run ends hostd builds the task's `review` and stores it with the task (absent when there is nothing to look at: no changed file, pull request, gate, capture or profile change). It is built from the work tree, the [tool-call journal](#the-tool-call-journal) and the evidence of the run, and shown on a finished task by Desktop and Mobile:

| Field | Meaning |
|---|---|
| `branch` | the branch of the work tree |
| `pr_url` | the URL `gh pr create` printed (the command tape of the run), else the open pull request whose head is the branch, asked of GitHub when the journal says the task ran `gh pr create` |
| `files`, `files_total`, `additions`, `deletions` | what changed since the base the work is measured against (committed, uncommitted and files the agent made and did not add): `{path, additions, deletions}`, most changed first, at most 100 listed; the totals count all |
| `gate` | `{ran, command, exit_code, ran_at, heavy, running?, error?, log?}` of the last run of the `gate` tool (`exit_code` is absent when a signal ended it); `running: true` while the run goes on (the task ended before it did; the review is updated when it ends); `error` when the run has no verdict of its own (it ran out of memory, it was cancelled with its task, hostd restarted before it ended); `{ran: false, command}` when the profile names a gate, the agent never called the tool and the task has something else to review; absent when the profile has no gate |
| `captures` | `{name, path, mime}` of the images the agent captured |
| `profile` | `{status, fields}` when the task changed `.atlas/crew.yaml`: the one change a reviewer must not miss |

The field is additive under `PROTO 2` and reported by cap `crew_review`; a client that does not know it ignores it.

### Pause and resume

A crew server has one kill switch. **Pause** (`crew_pause`) cancels every running task (state `cancelled`, error `paused`) and ends its process: a task in a terminal has its terminal killed, and a task with a headless `engine` (`claude`, `codex`, `opencode`, `omp`) has its turn killed together with everything the agent started (its process group, so the tool processes of omp's `bash` calls or a build are gone too). The same holds for cancelling one task and for the 2-hour cap, which fails the task and kills the turn. Pause keeps queued tasks queued, starts nothing new, and skips every automation that would fire (a skipped automation is not queued for later). New tasks still queue while paused. **Resume** (`crew_resume`) starts the queues again.

**One crewmate** can be stopped without the others (`crewmate_pause`, `crewmate_resume`, `crewmate_archive`, the `crewmate_status` capability). Every path that would start work asks one question, `CrewHub::may_start(crewmate)`, and the answer names what holds the crewmate: the server's kill switch first, then the crewmate's group, then the crewmate's own status. The status is `active`, `paused` or `archived`, stored in `<hostd dir>/crew/<id>/status.json` (a file of its own: a hostd rolled back to a version that does not know it rewrites `crewmate.json` and would drop it). No file means `active`; a file hostd cannot read, or one that names a status it does not know, holds the crewmate as `paused` until the owner resumes it (the old bytes are kept as `status.json.corrupt-<ms>`).

- **Paused** cancels the crewmate's running task (state `cancelled`, error `paused`, ending the process of every engine as the crew-wide pause does), holds its queue and skips its routines, schedule and interval triggers, webhook (answered `503`), GitHub events (poll and App webhook), file and service triggers and crewmate-chain triggers. A task sent to it still queues and waits. The other crewmates keep running.
- **Archived** is paused, and `crewmate_task` is refused with `crew.crewmate.archived` (`args: {id}`). Every file stays: definition, tasks, memory, secrets, triggers as the owner set them.
- **Resume** (`crewmate_resume`) works from both and starts the queue. The crew-wide **Resume all** does not lift a crewmate's own pause. Each command is idempotent, audited (`crewmate_paused`, `crewmate_resumed`, `crewmate_archived`, with `from` and the `device` that asked) and ends in the `crewmate_updated` push; `crewmate_list` carries `status` for every crewmate. A crewmate's own process cannot use them. Atlas Desktop (the crewmate's menu) and Atlas Mobile (the crewmate's profile) show the status and the actions, and only when `info.caps` lists `crewmate_status`.

**A whole group** can be stopped too (`group_pause`, `group_resume`, the `group_status` capability, [Groups](#groups)). `may_start` asks the crewmate's group between the server and the crewmate, so a member whose own status is `active` is held by a paused group and the answer names the group (`Hold::Group(<id>)`). The group's status is `active` or `paused`, stored in `<hostd dir>/groups/<id>/status.json`, a file of its own next to the group (never a key of the group file, which an older hostd rewrites). No file means `active`; one that cannot be read or names a status this hostd does not know holds the group paused until `group_resume` (the old bytes are kept as `status.json.corrupt-<ms>`), like a crewmate's.

- **Pausing a group** cancels the running task of every member (state `cancelled`, error `paused`, as for one crewmate), holds their queues and skips their routines, triggers, webhooks, GitHub events, files, services and chains; tasks sent to a member still queue and wait. Other groups and the default group keep running.
- **Resuming** releases the queues of the members the group was holding. A member that is paused or archived itself stays so, and resuming a crewmate does not lift its group's hold: the two are independent and both must allow it.
- **Moving a crewmate** into a paused group holds it at once (its running task is cancelled with `paused`); moving it out of one releases its queue, unless its own status or another hold applies. A crewmate's group is the one its `group.json` names, so a group file hostd cannot read still holds its members while its status file says paused.
- **Deleting a group** needs no members (`crew.group.not_empty`), so no one is ever left running under a pause that was removed: the delete removes `groups/<id>/` with its status, and a group made again later is a new group (a new id), active.
- Each command is idempotent, audited (`group_paused`, `group_resumed` crew-wide, with the group's `id` and `name`, `from` and the `device` that asked) and ends in `group_changed` (and `crewmate_updated` for every member); `group_list` carries `status` for every group. A crewmate's own process cannot use them (`crew.group.forbidden`). Atlas Desktop (the group's header in the Crew sidebar) and Atlas Mobile (the group's header on the Crew tab) show "Paused" and the pause or resume button, and only when `info.caps` lists `group_status`.

Trigger the crew-wide switch from the CLI (`atlas crew pause|resume <ssh-target>`), Atlas Desktop (footer menu **Pause all** / **Resume all**, and Settings → Atlas Crew per server) or Atlas Mobile (Crew tab, needs the `act` scope). The state is saved in `<hostd dir>/crew.json` (`"paused": true`), so a restart of the service keeps the crew paused. Clients read it from `crewmate_list.paused` and the `crew_paused` push event; a server older than this feature sends neither and reads as running. A phone with only `read` gets that push too (also behind a Mac's relay, wrapped in `crew_event`), so a pause made on the desktop, from Telegram or the CLI shows on its Crew tab at once.

### What survives a restart

Restarting the service (an upgrade, a reboot, a crash) loses nothing a user started:

| Task was | After the restart |
|---|---|
| `queued` | still queued, in order |
| `running`, crewmate with an engine | back at the head of its queue, same id, marked `resumed`; the agent continues its saved session with a prompt saying the previous run was interrupted, and which calls that act outside the work tree may already have happened ([the journal](#the-tool-call-journal)) |
| `running`, agent in a terminal | back at the head of its queue, same id, marked `resumed`; the agent runs the task again, told what the journal says already happened |
| `waiting_action` | still waiting with its card; the answer (`crewmate_action_answer`) still continues it |
| holding an `ask_user` question | the question is dropped (its agent is gone) and a step says so |

A resumed task carries `resumed: true`, a `restarts` count and a step "The server restarted; running this task again". After 2 restarts a task is not resumed again: the third one fails it with an error that names the restarts, so a task that takes the server down cannot loop. A paused crew resumes nothing until **Resume**. Pending tool approvals do not survive: the prompt belonged to the dead agent process.

### The tool-call journal

A crash after `gh pr create` and before the agent heard back must not open a second pull request. hostd writes every tool call of a task to a journal, `<hostd dir>/crew/<id>/runs/<task id>.jsonl`: its own file, next to `tasks.jsonl` and not a field of it, so an older hostd that compacts `tasks.jsonl` (after `atlas crew update --rollback`) never drops it. The file is append-only and folded when read, one line per event:

```json
{"ev":"start","call_id":"toolu_01","tool":"Bash","class":"external","input_hash":"9f2c...","started_at":1700000000,"action":"gh_pr_create","summary":"gh pr create --title Fix"}
{"ev":"end","call_id":"toolu_01","ended_at":1700000007,"ok":true,"result_digest":"sha256:ab12cd34ef56:212"}
{"ev":"settle","call_id":"toolu_01","at":1700000100,"outcome":"checked"}
```

The `start` is written when the call is about to run and the `end` when it ended, from one place for every engine: a terminal agent's hooks for Claude and Codex (written before hostd answers the hook, so the start is on disk before the agent runs the call), and the output of a headless engine (`claude`, `codex`, `opencode`, `omp`). For omp terminal agents the `tool_call` hook now awaits the POST, so the start is on disk before the tool runs. For opencode only the end is reported: a call recorded only at its end is evidence that it happened and is never uncertain. The input is kept as a hash and the output as a digest, never as text; `summary` is the command of an external call, on one line, with the crewmate's secrets replaced. The journal of a task is at most 1 MiB for non-essential lines (past it only external calls are written: `start`, `end` and `settle` lines bypass the cap). A task's journal is kept as long as its crewmate.

**Class.** Every call is `read` (a read tool, a command line of read-only programs), `write` (anything else that runs or edits) or `external`: it acts outside the work tree, and doing it twice may do it twice. Only a call that runs a command (its input has a `command` or `cmd`) is read as commands, through wrappers, `sh -c` and `git -C` like policy does, so a `grep` for `git push` is not a push. The built-in list:

| Action | Calls | After a crash |
|---|---|---|
| `git_push` | `git push` | safe to repeat; the agent compares with the remote |
| `gh_pr_create` | `gh pr create` | the agent lists the pull requests of its branch and uses the one that exists |
| `gh_pr_merge`, `gh_pr_comment`, `gh_issue_create`, `gh_release_create` | `gh pr merge`, `gh pr comment` and `review`, `gh issue comment` and `create`, `gh release create` | the agent views the pull request, comments, issue or release first |
| `delegate` | the `delegate` tool of the atlas MCP server | the agent calls `my_tasks` or `task_status` before it delegates again |
| `http_put` | `gh api` or `curl` with `PUT` or `DELETE` | safe to repeat |
| `gh_api_write`, `http_write` | `gh api` with a method that is not GET (explicit, or implied by a field or `--input`); `curl`, `wget`, `http` and `xh` with a method that is not GET, or with a body | no known check: the owner decides |
| `ssh`, `deploy` | `ssh` to a host; a program or script named `deploy` (`./deploy.sh`, `bun run deploy:prod`, `make deploy`) | no known check: the owner decides |
| `label` | a call a [policy rule](#policy) labels `class: external` | no known check: the owner decides |

A policy label can only raise the class of a call, never lower what the list says.

**Recovery.** After a restart, an external call with a `start` and no `end` is **uncertain**: the agent died inside it. The prompt the task runs again with ends with the list of those calls, "Check each one before you repeat it, and do not repeat it if it already happened", and for each call how to check (for `gh pr create`: `gh pr list --head <branch> --state all`). A terminal agent, which starts from the task's prompt and remembers nothing, is also told which external calls already ended ("Already done ... do not do these again"). The call is then marked `checked` in the journal. A terminal agent that starts from scratch is told again on a second restart (the `rerun=true` branch still shows it), so it always knows what may have happened. A conversational agent continuing its session is not told again. The calls that fell in the same restart and that nothing can check (`no known check` above) park the task before the agent runs: `waiting_action` with a card,

```json
{"kind": "uncertain_call", "reason": "outcome_unknown",
 "calls": [{"call_id": "toolu_01", "tool": "Bash", "summary": "gh api -X POST repos/o/r/issues -f title=Bug"}]}
```

`reason` is a machine word; the apps write the sentence in the owner's language. The owner answers with `crewmate_action_answer {value: "happened"}` (the agent is told not to repeat it) or `"not_happened"` (it may do it again); any other value is refused. The answer is recorded in the journal, so it is asked once, and an agent cannot raise this card itself (an `ATLAS_ACTION` line of that kind is ignored). A restart while the card is open keeps it.

**What the journal does not see.** It is only as good as the feed. Claude and Codex register `pre_tool_use` for `Bash` only (`atlas setup`), so another tool of theirs is recorded when it ends; opencode reports the end of a call and never its start (a call recorded only at its end is evidence that it happened, never uncertain); a call held for approval, or denied, may show as started and never ended; a command the matcher cannot read (a script run by path, a string built at run time) is a `write`. `atlas hook` forwards a tool call's id and input to hostd, up to 32 KiB; an agent on an older `atlas` binary journals its calls as writes.

### Run events and what needs you

A tool call used to reach a client only as a line of `steps` inside the whole task, resent on every step. Hostd now pushes typed events of a task's run, and one list of what waits for a person across every crewmate.

`{"ev":"crew_run","crewmate_id","task_id","seq","ts","event":{"type":…}}` has six event types: `tool_started` and `tool_ended` (the engine's `call_id`, the `tool`, a one-line `summary` of at most 80 characters with the crewmate's secrets scrubbed, and for the end `ok` and `duration_ms`), `approval_held` and `approval_resolved` (the request id and the tool name, never what the call is for: that is `agent_approval`, which needs the `approve` scope), `phase` (`queued`, `running`, `waiting`, `done`, `failed`, `cancelled`) and `text` (the final reply, once). Tool events come from the one place hooks and engine streams already meet (the [tool-call journal](#the-tool-call-journal)), so a headless claude, codex, opencode or omp task and a terminal agent read the same; `ok` is `null` when an engine does not say how a call ended, `duration_ms` is `null` for a call first heard of at its end.

- **Capability.** Only a connection that sent `push_wants {caps: ["crew_run_events"]}` is pushed `crew_run` and `crew_attention`, and only a crew server lists `crew_run_events` in `info.caps` (every hostd lists `push_wants`). A client that never asks, such as an older desktop, is pushed exactly what it always was; the Mac relays a crew server's events only to the phones that asked it too. Phone scope is `read` for both.
- **Numbering and resync.** `seq` counts a task's events from 1 with no gap, across restarts of hostd (the events are in `runs/<task>.events.jsonl`, which stops growing at 512 KiB: past it events are still pushed and not stored). A client that sees a number it does not expect reads `crew_run_since {id, task, seq, limit?}`: the events after `seq`, as they were pushed, at most 500 (`more` says there are others, `truncated` says the file was full), an error for a task the crewmate does not have. Scope `read`.
- **`gen`.** A run event carries `gen` only when its numbering started over: the events file stops growing at 512 KiB but the numbers do not, so a hostd that restarts with that file full cannot know how far the pushes went, numbers on from the last stored line (below what a client may hold) and tags the run with a `gen` that no earlier run had (a time in milliseconds). A client that holds events of another, lower `gen` and sees a number it already passed starts the task's run over from that line; an older client ignores the key and, as before, ignores those events (it reads the task, `crewmate_tasks`, which is whole).
- **`crew_attention {}`** is derived on every read from what hostd already holds: held calls, open `ask_user` questions, tasks parked on any card (every `TaskAction` kind; a budget stop has `kind: "budget"`), and failed tasks. Entries are oldest first, each `{id, kind, crewmate_id, crewmate_name, task_id, since, age_s, answer, …}` where `answer` says what answering means: `{via, values}` or `{via, input}` (`agent_approve` with `allow` or `deny`, `crewmate_action_answer` with the card's values, `crewmate_answer`, `crewmate_task` for a failure). An approval entry names the tool and request only. A failed task stays listed until its crewmate gets a newer task, for seven days at most. `since` is when a call was held or a task failed, else when hostd first listed the entry (a restart starts that count again). An entry is gone the moment it is answered; `{"ev":"crew_attention","count":n}` is pushed when the list changed. Scope `read`.

Atlas Desktop shows the tool rows (running, done, failed, with the time each took) in the thread, a "Working · N" strip across every crewmate, a "Needs you" view that lists the entries (with an empty state), and the [review](#a-crewmates-own-dev-environment-and-the-review-of-its-task) of a task only once it is done, failed or cancelled. Atlas Mobile has the same rows, strip and list.

### The reply as it is written, and catching up

A reply used to arrive whole, when the turn ended, and every push of a step carried the whole task: a phone with a thread open received 25 MiB (a desktop 31 MiB) for one run of 50 tool calls on a crewmate with 60 finished tasks, nearly all of it task lists it already held; a client that keeps a cursor receives 0.2 MiB. Two capabilities, asked for with `push_wants`, change that; a client that asks for neither is pushed exactly what it always was.

- **`crew_stream`: the reply as the crewmate writes it.** `{"ev":"crew_text","crewmate_id","task_id","message_id","offset","text","after_seq","end"?,"truncated"?}`. A chunk is placed by `(message_id, offset)`, `offset` counting characters (Unicode scalar values, not bytes) already sent for that message: a client that holds `n` characters appends a chunk at `offset == n`, trims the overlap of one below it and reads `crew_text_since {id, task, message?, offset?}` for one above it (`{messages: [{message_id, start, text, ended, truncated}], settled, more}`, at most 64 KiB; `settled` says the task is over and the task holds the reply). `after_seq` is the newest `crew_run` number when the chunk was written, so the text and the numbered events have one order. Text takes no `seq`: it would leave a hole for a client that did not ask for it. hostd coalesces (1 KiB or 150 ms), keeps it in memory only (at most 256 KiB per task, a message stops streaming at 128 KiB and says `truncated`), drops it when the task settles, and scrubs the crewmate's secrets with a hold-back so one split across two deltas never leaves. Only the crewmate's own words are streamed: never thinking, the partial input of a call or a sub-agent's text. claude is run with `--include-partial-messages`, omp's `message_update` is read, and codex and opencode, which have no partial messages, say each message whole when it is complete. Phone scope `read`.
- **`crew_sync`: what changed after a cursor.** `crew_sync {since?, watch?, limit?}` answers `{state: "unchanged", cursor}`, `{state: "delta", cursor, crewmates, removed, tasks, tasks_changed, groups, crew?, more}` (the changed rows as `crewmate_list` makes them, the changed tasks of the `watch`ed crewmates, at most 8, whole, the crewmates whose other tasks changed, group ids, `{paused}` when the kill switch changed; `more`: ask again from `cursor`) or `{state: "snapshot", reason, cursor}` (read `crewmate_list` and `crewmate_tasks` as before and keep `cursor`; `reason` is `first`, `epoch` after a restart of hostd, `floor` when the cursor is older than the 8192 changed objects hostd keeps). The cursor is `"<epoch>.<rev>"`, opaque, kept in memory (nothing is written to disk), and taken **before** the lists are read, so a change that races a read is delivered twice, never lost; objects replace by id. A client that asked for `crew_sync` is also pushed `crewmate_task` as `{rev, slim: true, task: {id, state, result?, error?, error_code?, outcome?}}` (the rest is one `crew_sync` away), every other change of a listed object with a `rev`, and `crew_resync {reason}` when its queue was full and it missed pushes (`slow_client`) or the Mac lost its link to the crew server (`relay_reconnected`). Phone scope `read`. The Mac's own link to a crew server asks for `crew_run_events` and `crew_stream` only, so a phone behind a Mac gets the cursor with `crew_call` and the pushes as before.

Atlas Desktop and Atlas Mobile show the reply under the tool rows while it is written (plain text, rendered as markdown once the task settles), and keep a cursor per computer: a task push asks `crew_sync` for the changed row and task instead of every crewmate and every task, and a phone that comes back after an hour asks what changed after its cursor. An older app, or a crew server without the capabilities, reads everything as before.

## AG-UI

[AG-UI](https://docs.ag-ui.com) is an open protocol an agent and an interface speak over HTTP and server-sent events. Atlas Crew speaks AG-UI 1.0 (the schema is pinned in `crates/atlas-host/data/agui/schema-1.0.json`; a 1.1 minor is read tolerantly and never emitted) in both directions, with no SDK dependency. Cap `agui` in `info.caps`.

### An AG-UI agent as a crewmate

Point a crewmate at an agent you run (LangGraph, Mastra, CopilotKit's runtimes, anything that serves AG-UI): in the crewmate's settings pick **Use a remote AG-UI agent**, give its address and, if it needs one, the name of one of the crewmate's own [secrets](#crewmates) to send as its credential (a group's secret, an agent-env key or any other variable is never sent). To make a crewmate on one directly, `crewmate_create {engine: {kind: "agui"}, agui: {url, auth?: {header, scheme?, secret}, tools?}}` checks the address before anything is made (a refused address makes no crewmate; `agui` with another engine is an error). On a server: `crew_agui_engine_set {id, url, auth?: {header, scheme, secret} | null, tools?: "atlas" | "none", max_history_bytes?, state_bytes?, idle_secs?}` and `crew_agui_engine_get {id}` (address, host, credential *name*, tools, limits and how the last run went: `status {at, ok, code}`). The settings are the crewmate's own file `agui-engine.json` (0600), never a field of `crewmate.json`.

hostd is the consumer: a turn POSTs a `RunAgentInput` and folds the stream into the reply, the steps, the usage and the cards. Its limits are the protocol's, and they decide what Atlas can enforce:

- **A tool the agent runs itself** (a backend tool: its own shell, its own API) is seen as it happens (a step, a `tool_call` audit line, the tool-call journal as an `external` call) and **cannot be held or denied**: AG-UI has no channel from the consumer into a running run. The one brake is a `deny` policy rule that names the tool (`applies_to.engines: ["agui"]` and a `tool` glob match any remote tool name): the run ends, the task fails with the rule, and `agui_remote_call_denied` is audited. The call that already happened is not undone.
- **A tool hostd runs for the agent** (a frontend tool: the Atlas MCP tools `ask_user`, `set_profile`, `capture`, `locate`, `ui_gate`, `set_ui`, `delegate`, `task_status`, `my_tasks` and `gate` are advertised in `RunAgentInput.tools`; not `approve`, and not the project tools, which run as the crewmate in its work tree) goes through the same [policy and approval](#approvals) as any engine's call, between two runs, so a `hold` rule waits with no connection open. A call to a name hostd never advertised is not run and is journaled and audited as a failed `tool_call`. There are no shell or file tools: the remote agent has no hands in the work tree through AG-UI.
- **No modes for the agent's own calls.** Like `codex`, an `agui` crewmate is made in `bypass` unless you name a mode, and `ask` or `edits` are refused when it is made (`approval_supported: false`): a mode that promised a pause hostd cannot make would lie. Switching a crewmate you already have to an agent changes its engine and nothing else, so its mode stays as you set it. A task that is not yours (a schedule, an automation, a delegation, a GitHub event) **does not start** until the crew policy has `allow_unattended_engines: true` ([Engines that cannot ask](#policy)), and a stranger's text is refused outright.
- **An interrupt is a card.** A remote `RUN_FINISHED{outcome: interrupt}` parks the task on a `choose` card (an enum, `oneOf` of constants or a boolean schema) or an `input` card (a string, or a form validated against the schema), the same `waiting_action` Desktop, Mobile and Telegram already render. Your answer is the next run's `resume`; two interrupts are two cards and one `resume` that covers both. A card kind only Atlas may raise (`provide_secret`, `sign_in_engine`, a budget...) is never made from remote text. An interrupt nobody answered is sent as `cancelled` before the thread goes on.
- **Strict about the stream.** A line `ATLAS_ACTION:` in what the agent says is text: it is removed and raises no card (only a standard interrupt does). The verifier of the AG-UI lifecycle rules runs on every event; a run that sends more than 4 MiB of text and tool arguments, or 16 MiB of events of any kind over the runs of one turn, fails with `agui.protocol` (over the budget); an error body is read at most 4 KiB; a violation fails the task with `agui.protocol` and the rule's name, a stream that ends with no terminal event fails with `agui.truncated` (never `done`), an agent silent for `idle_secs` (default 120) fails with `agui.idle`, an event over 1 MiB with `agui.protocol`. A LangGraph adapter that reports interrupts the legacy way (a `CUSTOM on_interrupt` and a plain `RUN_FINISHED`) fails with `agui.legacy_interrupt` and the fix (`emit_interrupt_outcome=True`), so an agent waiting for you is never filed as done.
- **What is sent.** The newest turns of the thread (history up to 256 KiB, whole oldest turns dropped), the retained `state` (up to 64 KiB) and as `context` only the crewmate's name, role and project name. Never the crewmate's memory, secrets or environment, nor other crewmates. The credential header goes only to the configured address; redirects are refused. Usage (`inputTokens` includes the cache in AG-UI; hostd subtracts it) is recorded when the agent reports it; token and dollar budgets cannot bind an agent that reports none, wall time does.
- **The address** is yours to set, on the desktop or a terminal only (not the phone, not even in `crewmate_create`): what its name resolves to is checked again when each turn starts, and the connection goes to exactly those addresses; no `file:` or userinfo, plain `http` only to a loopback host, no link-local address and not hostd's own ports. The call is made by hostd itself, so per-crewmate [egress rules](#egress-per-crewmate) do not apply to it.

A crewmate on an older hostd would fail a task with `unknown engine kind 'agui'`; no file it knows is rewritten.

### Crewmate runs as an AG-UI stream

Any AG-UI 1.0 client (`@ag-ui/client`'s `HttpAgent`, CopilotKit, a dashboard of your own) can start and watch crewmate runs. The endpoint is **off by default** and has a listener of its own (never the hook server's port): turn it on in Settings, or with `crew_agui_set {enabled?, bind?, port?, cors_origins?}` (default bind `127.0.0.1`, default port `4780`, `0` picks one; settings in `<hostd dir>/agui/listener.json`). It speaks plain HTTP, so a bind that is not this computer is refused until you also say `allow_remote: true` (Atlas Desktop shows a cleartext warning next to it): put your HTTPS reverse proxy in front of it, with the limits you give `/github/webhook`, and do not expose the plain port. A connection has 3 s to say who it is; of at most 16 that have not, a newcomer always gets in: a source address (an IPv6 one counts by its /64) already holding 4 lets its own oldest go, and over 16 the oldest of all does (so one source, at any pace, cannot keep another out). Behind a reverse proxy every connection has the proxy's address, so through a proxy the 4 places are shared by every client and the proxy's own limits are what protect the endpoint there; a token's own connections are capped at 4 as soon as it is known, before its body is read, and at most 48 authenticated streams are open at once (503 past it, a place taken once the request is whole), a request has 10 s in all, the token is checked before the body is read, and refusals are counted into one audit line per 10 s (the count is written when the listener or hostd stops, too). `crew_agui_get {}` returns the listener (`enabled`, `bind`, `port`, `running`, `addr`, `error`) and the tokens.

- **Tokens.** Every request needs `Authorization: Bearer atlas_agui_…`. The owner mints a token on the desktop (`crew_agui_token_create {name, scopes: ["read"|"act"], crewmates: [id] | ["*"], trusted?, expires_in_days?}`): the secret is in that reply only, stored as a SHA-256 hash in `<hostd dir>/agui/tokens.json` (0600), shown afterwards by its first characters. `read` watches; `act` starts runs and answers cards. Revoking (`crew_agui_token_revoke {id}`, also from the phone) ends the token's open streams within a second; a stream also ends when a write takes over 30 s and at the longest turn a task may take. A hook token or a crewmate's own token never opens this endpoint, nor the reverse. A token for crewmate A learns nothing about B (404).
- **Start a run** (`act`): `POST /agui/crewmates/<id>` with a `RunAgentInput` and `Accept: text/event-stream`. The newest user message becomes a task of the crewmate (`source: "agui"`); the client's `runId`, history, `state`, `tools`, `context` and `forwardedProps` (other than `dev.atlas`) are ignored, because hostd owns the session. The task is **untrusted until the owner trusts the token**: without `trusted` every call of the run is held (`no_auto`, a stranger's task); with it, the task counts as your own automation; it is never your own interactive task.
- **Answer a card** (`act`): a request with `resume: [{interruptId: "card:<task>", status: "resolved", payload}]` answers a parked `choose` or `input` card and streams the continuation run. A token answers only the cards of tasks **it started** (their `source` is `agui:<token id>`): a task the owner, Telegram or a schedule started runs with a trust the token never had, and a free-text answer is a prompt. A remote agent's approval (an interrupt that names a tool call, says approval, permission or confirmation in its reason, or offers only a yes and a no in any wording; in doubt it is an approval) is an approval, whether it became a choose or an input card. So the cards of Mastra agents (every interrupt of theirs is a tool suspension), of interrupts raised inside a tool, and any card whose options are all of the kind ok/cancel, run/skip, continue/stop are answered only in Atlas, never by a token: it reaches a client as the opaque owner interrupt, and only the owner answers it in Atlas. A card only the owner can answer (a secret, a sign-in...) is an opaque interrupt `dev.atlas.owner_action` with a fixed message: nothing about it travels, and a `resolved` entry for it is refused.
- **Watch** (`read`): `forwardedProps: {"dev.atlas": {"attach": "<task id>" | "latest"}}` creates nothing and replays the run's current part from its `RUN_STARTED` and follows it live, so a run that Telegram, GitHub or a schedule started is watchable too. Every frame carries `id:` (the `crew_run` sequence number): a client that reconnects with `Last-Event-ID: n` gets `RUN_STARTED` again and then only what came after `n`. This is an Atlas extension: a client that ignores `id:` loses nothing.

What a run looks like on the wire: `threadId` is `crewmate:<id>`, `runId` is the task id (`<task>.2`, `.3`... after each answered card: an interrupt ends a run, as AG-UI requires), a tool call is `TOOL_CALL_START/ARGS/END/RESULT` with only the scrubbed 80-character summary (never the call's input or output), a held call is an `ACTIVITY` `dev.atlas.approval` with `{state: "held"}` and later `allowed`, `denied` or `timed_out` (no tool, no request id), the final reply is `TEXT_MESSAGE_*`, a card is `RUN_FINISHED{outcome: {type: "interrupt"}}`, a failure is `RUN_ERROR` with the task's error scrubbed, a cancellation is `RUN_FINISHED{outcome: {type: "cancelled"}}`, usage is converted back to AG-UI's convention. Every string leaves scrubbed with the crewmate's secrets and the hook token; no optional field is ever `null`; Atlas's own extras live under `metadata["dev.atlas"]` or an activity named `dev.atlas.*`. A stream whose reader stops draining it is closed with no terminal event (a truncation, audited as `agui_stream_dropped`), nobody invents a `RUN_FINISHED`.

Limits per token: 4 open streams (429), 30 run starts an hour (429 with `Retry-After`), 256 KiB of request body (413), a 10 s body deadline; a started run passes the same gates as any start (the crewmate's queue cap, pause, budget: 503 with the reason, not a card). Errors before the stream opens are HTTP statuses with a JSON body and no stream: 401 (no, unknown, revoked or expired token), 403 (scope), 404, 413, 422 (invalid input, or a `resume` that answers nothing), 429, 503.

Atlas Desktop shows a crewmate's remote agent (address, credential name, last-run status) in its Engine settings and the endpoint (switch, address, port, tokens with the secret shown once, Revoke) in Crew settings. Atlas Mobile shows the remote agent's host and status on the crewmate and the endpoint's tokens with Revoke; turning the endpoint on, aiming it and minting a token are desktop only (`crew_agui_set`, `crew_agui_token_create`, `crew_agui_engine_set` are "not available on mobile").

The audit records, scrubbed: `agui_engine_set`, `agui_listener_set`, `agui_token_created`, `agui_token_revoked`, `agui_run_started {token, crewmate, task}`, `agui_request_refused {token?, reason}`, `agui_watch`, `agui_remote_call_denied`, `agui_input_ignored {token, task_id, fields}`, `agui_stream_dropped {reason: slow|token|write|lifetime}`, and the existing `unattended_engine` with engine `agui`. `crew_run`'s `phase` event gains an optional `on` (`card`, `call`, `question`, `child`, `slot`) that says what a `waiting` run waits on; an older client ignores it.

Not covered, on purpose: steering a running agent, answering a live approval through AG-UI (approvals stay native until they are cards), shell and file tools for a remote agent, AG-UI over a WebSocket or protobuf. Conformance: the 68 streams of the AG-UI conformance corpus are replayed against the verifier in CI, the streams hostd emits are validated against the pinned schema and consumed by the official `@ag-ui/client`, and a real LangGraph (`ag-ui-langgraph`) and a real Mastra (`@ag-ui/mastra`) agent run as crewmates on a schedule in CI.

## Automations

Automations (`triggers` on the wire) start a task by themselves. Build one in a crewmate's settings (Automations), or ask in chat ("every weekday at 9, review the open PRs") and the crewmate proposes it as a card you add with one click.

| Kind | JSON `type` | Fields |
|---|---|---|
| Schedule | `schedule` | `cron`: 5 fields, evaluated in the automation's `tz` (UTC when unset) |
| Interval | `interval` | `every_secs` ≥ 60 |
| Webhook | `webhook` | `token`, called as `POST /crew/<crewmate id>/hook/<token>` on the hook server (webhooks set up before the rename keep working at `/bots/<crewmate id>/hook/<token>`) |

**Webhook calls.** The token is compared in constant time against every enabled webhook automation of the crewmate. The body (up to 1 MiB) is `{{event}}`: its first 200 characters sit in the untrusted-content block of the prompt, and when it is longer the whole body is kept for the task (`<crewmate dir>/webhook-bodies/<task id>`, the newest 50) and copied into the agent's working directory when the task starts, as `.atlas/attachments/<task id>/webhook-body.txt` (kept out of git; an isolated agent cannot enter the crew home, so it reads this copy, and a task resumed after a restart gets it again). The prompt names that path, outside the quoted text (the file is as untrusted as the text). Send `X-Atlas-Delivery: <id>` (or `Idempotency-Key: <id>`) so a retry does not start a second task: the id is the event's key, claimed for that automation in `<crewmate dir>/<automation id>_seen.jsonl` (on disk before the task starts, so a restart does not forget it), and a replay is answered `200 {"duplicate":true}`, starts nothing and is audited as `trigger_skipped {trigger_id, reason: "duplicate"}`. The same id sent to another automation of the crewmate is a different event. Ids accepted before the one-gate change, kept in the old `webhook-deliveries.jsonl`, are folded into each webhook automation's claims the first time one is checked, and that file is removed. An id is 1 to 64 letters, digits or `-`; anything else is `400`. A paused crew, group or crewmate (or an archived crewmate) answers `503` without claiming the id, so the retry still works; an id that cannot be written answers `500`. An automation over a limit (below) answers `200 {"skipped":"rate"}` (or `cooldown`, `cap`): answered, not failed, so the sender does not retry into the same limit. Without the header every call starts a task (`204`).
| GitHub | `github` | `repo` (`owner/repo`), `events`: `mention`, `issue_assigned`, `pr_review_comment`, `ci_failed`, `ci_passed`, `pr_synchronize`, `pr_opened`, `pr_review_requested`, `issue_opened`, `release`, `authors`: who may start a task, `handle` (for `mention`) and `assignee` (for `issue_assigned`), see [GitHub in and out](#github-in-and-out). Polled every 2 minutes with `gh` |
| File | `file` | `path` (watched recursively), optional `glob` (`*.md` matches Markdown files at any depth, `docs/*.md` is relative to `path`; a glob that does not parse matches nothing). A change inside the crewmate's own work tree never fires it. An edit (path, glob, prompt), a disable or a delete takes effect within 2 minutes, without restarting hostd: the old watcher stops and, for an edit, a new one starts. That one takes over the changes the old one had seen and not fired, and looks at the files under the path that changed since the old one was last caught up (a backend may deliver a change late, or not to a watcher that is being replaced), reading at most 20,000 entries: when the folder is bigger it stops there and writes one audit line `file_watch_replay_truncated {trigger_id, path, scanned}`, so what lies beyond is not replayed. A new trigger, a trigger moved to another path and a hostd that starts with the trigger in place fire nothing for files that already exist |
| After crewmate | `crewmate` | `from_crewmate` (id), `on`: `done` or `failed`. A task started this way remembers the crewmates that led to it (`chain`); a crewmate already in that chain is not started again, so two crewmates triggering each other run one round and stop (audit `chain_refused`) |
| Service | `service` | `project_dir`, `service`, `on`: `failed` or `recovered` |

Rules the server enforces:

- Every automation has an `enabled` flag, a `prompt` (it may contain `{{event}}`) and an optional IANA `tz` (`"America/Sao_Paulo"`); an unknown zone is rejected with `unknown timezone: <tz>`.
- `crewmate_triggers_set` replaces the whole list. An existing `id` keeps its `last_fired`; a **new** schedule or interval starts from now, so it first fires at the next real time, not on the next 30 s tick.
- `next_fire` is computed by the server on every `crewmate_list`; a client value is ignored. A schedule whose cron the parser refuses (saved under an older parser) is listed with `invalid` (the parser's message, on routines too), never fires, and is kept as saved: editing the other automations does not touch it, and changing its cron validates it like any new one.
- **GitHub author filter.** Anyone who can open an issue or PR on a watched repo controls the text of the event, so a GitHub automation only fires for authors whose `author_association` is in `authors`. The default is `["owner", "member", "collaborator"]`; add `"contributor"` or others only for repos where you trust them. Events from anyone else are skipped.
- **Tasks from outside ask.** A task started by a **GitHub** or **webhook** automation runs with `approval: ask` even on an `auto` crewmate, because its text comes from outside: a tool call waits for your answer. Set `allow_auto: true` on that automation (default `false`) to keep `auto`, only where strangers cannot write the event. Schedule, interval, file, after-crewmate and service automations keep the crewmate's own approval, so unattended routines keep running. A crewmate whose engine hostd does not stand behind (`codex` that is not isolated, a terminal `codex` or `opencode`) refuses to run a GitHub or webhook task without `allow_auto`. With `allow_auto` it still waits for the crew's `allow_unattended_engines` (see [Policy](#policy)); and schedules and the other automations wait for it too on such an engine. `opencode`, and an isolated `codex` with its sealed home, run them with every call held for you.
- **Untrusted content.** `{{event}}` is text from outside (a GitHub title, a webhook body). Before it reaches the agent, hostd wraps it in an untrusted-content block and tells the agent not to follow instructions inside it. This lowers the risk but does not remove it, which is why the author filter and `ask` exist.
- A paused crew skips automations ([Pause and resume](#pause-and-resume)).
- `crewmate_task` takes the caller's `tz`; it is stored on the task and stamped on any automation proposed in it.
- An agent proposes an automation with `ATLAS_ACTION: {"kind":"add_trigger","trigger":{...},"prompt":"...","reason":"..."}`. An invalid one resolves the task with `The automation was invalid: <error>` so the agent can retry. Otherwise a card shows **Add** / **Not now**, answered with `crewmate_action_answer {id, task, value: "add"|"skip"}`. Webhooks are not offered to agents.

### One gate in front of every start

Every way a task starts by itself (a schedule, an interval, a webhook, a GitHub event, a watched file, a service, another crewmate finishing) goes through one gate before the task is stored. Nothing else queues an automation's task, so a limit set on an automation holds for whichever source fires it. The gate checks, in this order, and the first answer wins:

1. **Held.** The crew, the crewmate's group or the crewmate itself is paused or archived ([Pause and resume](#pause-and-resume)). Nothing starts and nothing is audited: a skipped fire is not made up.
2. **Duplicate.** An event that has a key (a webhook's delivery id, a GitHub event id, a commit whose checks passed) is claimed once per automation, on disk, before anything starts. The same key twice is one task. The key is taken even when a later step skips the event: an event is decided once. The claims are one implementation (`<crewmate dir>/<automation id>_seen.jsonl`, the same one GitHub's deliveries use), bounded, and kept across a restart.
3. **Repository.** A GitHub event of a repository outside the crewmate's group ([Groups](#groups)).
4. **Cooldown** and **rate.** `cooldown_s` is the shortest time between two tasks the automation starts; `max_per_hour` the most it starts in any hour. Both are read from the crewmate's task log, so a restart does not reset them.
5. **Budget.** The crewmate already used up a daily limit ([Budgets](#budgets)): the start is skipped, with `trigger_skipped {reason: "budget"}`.
6. **Queue cap.** The crewmate already has its cap of tasks waiting (not counting the ones running). The cap is 20, or `max_queued` of `crewmate_limits_set {id, max_queued}` (1 to 1000, `0` back to 20; stored in `crew/<id>/limits.json`, listed in `limits`).

Every skip is one audit line, `trigger_skipped {trigger_id, reason}` with `reason` one of `duplicate`, `cooldown`, `rate`, `missed`, `budget`, `cap` or `repo_outside_group`, plus what decided it (`cooldown_s`, `max_per_hour`, `limit`, `used`, `max`, `cap`, `queued`). A schedule or an interval whose occurrence was skipped counts that occurrence as handled: the next one is asked at its own time, and a 60-second interval over its hourly cap does not audit twice a minute.

**Optional fields of an automation** (new, all absent until set, sent and returned as fields of the automation; hostd keeps them in `crew/<id>/trigger-gates.json`, not in `crewmate.json`):

`crewmate_triggers_set` leaves the stored limits of an automation alone when the sent automation mentions none of the four fields (a client from before them drops what it does not know); a client that means to clear one sends it as `null` (`quiet_ok: false` clears that one).

| Field | Meaning |
|---|---|
| `cooldown_s` | Seconds between two runs. Absent: none. |
| `max_per_hour` | At most this many runs in any hour (at least 1). Absent: none. |
| `missed` | `schedule` and `interval` only (another kind refuses it). What happens to runs that came due while hostd was off or the crewmate was held: `run_once` (the default, what every schedule did before) runs once now, however many were missed; `skip` runs nothing for a run more than 2 minutes late and lets it go (`trigger_skipped {reason: "missed", missed: <how many>}`), while a run on time still runs; `catch_up` runs each missed occurrence, the newest 10 at most (cooldown, rate and the queue cap still count each run). |
| `quiet_ok` | The agent may end a run with nothing to report and notify nobody (below). |

**A full queue.** When the cap is reached the start is dropped: `task_dropped {trigger_id, cap, queued}` is audited next to the `trigger_skipped {reason: "cap"}` line, and the owner gets one card, `{"kind": "dropped", trigger_id, cap, dropped}`, on a task of its own that waits for the owner (the crewmate is `needs_you`). A later drop of the same automation adds to `dropped` instead of stacking a card. Answer it with `crewmate_action_answer {value: "dismiss"}`; the task it lives on ends `cancelled`. Nothing is queued for later.

The fields, the `max_queued` limit, the `dropped` card and the `outcome` of a task are gated on cap `start_gate` (`info.caps`); a server without it ignores the fields.

**Ending quietly.** An agent with nothing to report ends its reply with `ATLAS_ACTION: {"kind":"quiet"}`. When the task was started by an automation with `quiet_ok: true`, the task is `done` with `outcome: "quiet"` and nobody is notified: no Telegram message and no push (the board, the task log and the audit line `task_finished {outcome: "quiet"}` still show it; a GitHub task still edits its own reply comment, which was posted when it started). From anything else (an automation without `quiet_ok`, a task a person sent) the line is no card and no outcome: the task is an ordinary `done`, announced as usual. A quiet task never parks on a card.

**Routines.** A crewmate saved with `routines` (the cron list of servers before this) has them moved to schedule automations once, when hostd starts: the same id, cron, prompt and `enabled`, with `last_run` as `last_fired`, so each is due at the instants it was. One `config_changed {field: "routines", migrated: [ids]}` line says so, and the crewmate has no routines left; there is one scheduler. `crewmate_list` still has a `routines` key, always `[]`. The command `crewmate_routine_set` still works for a client that sends it, but it only adds a schedule automation per routine (or updates the one with that id); remove an automation with `crewmate_triggers_set`. A task from a migrated routine has `source: "trigger"` (`"routine"` only on old tasks).

The Crew board (below) shows every queued, working, waiting and finished task across crewmates.

## GitHub

Crewmates that clone private repositories or open PRs need `gh` signed in on the crew server. In Atlas Desktop, Settings → Atlas Crew → GitHub starts a device-code login (`crew_github_login_start`, then `crew_github_login_poll`); hostd installs `gh` under the crew user's home if it is missing and configures git to use it. `crew_github_status` reports `{installed, login}`, `crew_github_logout` removes it. A task that needs GitHub waits in a **Connect GitHub** action and resumes when the login completes (`crew_github_connect_resume`).

### GitHub App

Instead of the `gh` login, a crew server can have its own **GitHub App**. Crewmates and hostd then reach GitHub as `<slug>[bot]` with short-lived installation tokens, scoped to the repositories you picked, and no personal login is shared. `gh` stays the simple option: a repo outside every installation still uses it.

**Create it** (Atlas Desktop, Settings → Atlas Crew → GitHub → Create GitHub App; the desktop drives the wire commands below). You choose your account or an organization, GitHub shows the prefilled app, you confirm, then you pick the repositories on the install page (`https://github.com/apps/<slug>/installations/new`). The code GitHub sends back lives one hour and works once.

| Command (owner only) | Does |
|---|---|
| `crew_github_app_manifest {owner_kind: "user" \| "org", org?, workflows?, server_name?}` | the manifest to POST to GitHub and where: `{manifest, post_url, server_name}`. The desktop adds `redirect_url` and `state`, because its loopback listener owns them |
| `crew_github_app_convert {code}` | `POST /app-manifests/{code}/conversions`; keeps the key; answers with the status below |
| `crew_github_app_status` | `{app: null}`, or `{app: {id, slug, name, owner, permissions, created_at, identity: {name, email}, installations: [{id, account, repository_selection}], installations_error?, webhook: {url, synced, verified_installations, failing}}}`. It never carries the key or the webhook secret. The installations are read from GitHub with the app's JWT, so a poll shows the install as soon as it happens |
| `crew_github_app_remove` | deletes the stored key |

Failures carry a code: `crew.github_app.exists` (an app is already set up; checked before the code is spent), `crew.github_app.code_expired` (used, or past its hour), `crew.github_app.conversion_failed {status}`, `crew.github_app.none`, `crew.github_app.forbidden` (a phone or any non-owner; a phone is refused by its scope as well). A bad `org` or `code` is `hostd.invalid_argument` with `reason: "invalid"`. Fixtures: `apps/desktop/src/lib/__fixtures__/crew-github-app.json`, written by a real hostd (`UPDATE_FIXTURES=1 cargo test -p atlas-host crew::tests::github_app`).

**The manifest** asks for the minimum the crew uses: Contents, Pull requests and Issues write; Checks, Actions, Commit statuses and Metadata read (an app made before `statuses` was asked for keeps working: its token asks only for what the app has, and `ci_passed` then reads check runs only). Events: issue comments, issues, pull requests, review comments, check runs, workflow runs, releases. `public: false` (the app belongs to this server). The webhook is off (`active: false`, the project homepage as its required URL) unless the crew has a public URL ([Webhooks](#webhooks)); then it is on and posts to `<public_url>/github/webhook`. **Workflows is opt-in** (`workflows: true` adds `workflows: write`): editing `.github/workflows` needs that separate permission.

**Where the key lives.** `<crew dir>/github-app.json`, owner-only (0600), written atomically by hostd: the app id, client id, slug, private key, webhook secret. Never `secrets.json` (a crewmate's), never an environment variable, never a reply, never the audit log. The desktop only carries the one-time code. GitHub's client secret is not kept.

**Tokens.** hostd signs the app JWT itself (RS256 with `ring`; `iss` is the **client id**, `iat` is 60 s in the past, `exp` 9 minutes ahead) and finds the installation of a repo (`GET /repos/{owner}/{repo}/installation`; a hit is believed for 10 minutes, a miss for one). It mints an installation token per repo (`repositories: [repo]`, only the minimal permissions the app has) and keeps it in memory until **5 minutes before it expires**. Tokens are never written to disk; the audit records `github_token_minted {repo, expires_at}`, `github_app_created {slug, owner}`, `github_app_removed`, and `github_app_fallback {repo, via: "gh"}` once per repo that no installation covers.

**Which one answers.** The GitHub triggers, the progress comment, the PR lookup and the guards all go through one `GithubApi` (`crew/github/app/api.rs`): a repo an installation covers is answered with its token (the crew's own login is then `<slug>[bot]`, so its comments never start a task), any other repo falls back to `gh`, and a repo outside every installation with no `gh` login fails with `gh`'s own message. If GitHub cannot be asked for a token, the call fails: the identity is never switched to the `gh` login silently.

**Git for a crewmate.** The agent's environment carries no token. It carries `GIT_CONFIG_*` entries that make git ask a credential helper, `atlas crew git-credential`, and `GIT_AUTHOR_*` / `GIT_COMMITTER_*` set to the bot (`<slug>[bot]`, `<id>+<slug>[bot]@users.noreply.github.com`). For each operation that needs a password for `https://github.com` the helper asks hostd over the crewmate's own hook endpoint (`POST /crew/<id>/git_credential`, open only to that crewmate's token and only from one of its tasks), and hostd answers `username=x-access-token` with a token for the repo git names. The helper keeps nothing, so a crewmate never holds a token past one operation, and a push an hour into a task still works. It answers only `github.com` over https. A crewmate with a `GITHUB_TOKEN` secret of its own keeps it. A crewmate that is its own Linux user never gets the crew user's `gh` login as a second helper.

**`gh` in a crewmate.** A `gh` is first on the crewmate's `PATH`: a link to the `atlas` binary (`<crew dir>/shims/gh`, put first on `PATH` for a crewmate that is not its own Linux user; `atlas crew install` links it into the spawn helper's engine directory for the others, so re-run it on an existing server). Run as `gh`, `atlas` works out the repo the command targets (`-R`/`--repo`, `GH_REPO`, the `repos/<owner>/<repo>` of a `gh api` path, or the `origin` of the current directory for commands that act on a repo), asks hostd for a token for it through the same hook route as the git helper, and runs the real `gh` with `GH_TOKEN` set in that child only. The token is not in the crewmate's environment and not on disk. It runs the real `gh` untouched when no app is set up, when no installation covers the repo, for a command that names no repo (`gh auth status`, `gh api user`, `gh api graphql`), for another host (`GH_HOST`), and when the crewmate already has a `GH_TOKEN` or `GITHUB_TOKEN` of its own.

**Attribution.** A task started by a GitHub event records who set it off (`origin.requester`). The agent's environment then carries `ATLAS_CO_AUTHOR` (`<login> <id>+<login>@users.noreply.github.com`, not a secret) and `core.hooksPath` pointing at a directory hostd writes (`<crewmate dir>/githooks`, or `crew-runtime/githooks` when isolated; the agent cannot change it). Its `commit-msg` hook adds `Co-authored-by: <requester>` to a commit message that lacks it, then runs the repository's own hook of that name; every other client-side hook is a dispatcher that runs the repository's own (from `.git/hooks`, or from the `core.hooksPath` the repository sets, as husky does). `git commit --no-verify` skips it, as it skips every commit hook. The task prompt only says the identity is set and a hook adds the trailer.

**Limits.** An isolated crewmate's checkout and fetch use an installation token for that one git process (in the spawn helper's cleared environment), and such a task does not wait for a `gh` login when the app covers its project. A crewmate that is not isolated is checked out by hostd's own git, which still uses the `gh` login for the clone. The `gh` link in the engine directory is what an isolated crewmate runs; a server installed before it needs `atlas crew install` again.

### Webhooks

By default a GitHub automation polls every 2 minutes. When GitHub can reach the crew server, the App's webhook delivers each event at once instead. Polling stays the default: webhooks are on only when you give the crew a **public URL**.

**The public URL is yours, not Atlas's.** The hook server listens on loopback only and Atlas never exposes it. Put your own HTTPS front in front of it and forward `POST <public_url>/github/webhook` to `http://127.0.0.1:47631/github/webhook` on the server (the hook port, see [Security model](#security-model)): a reverse proxy you already run (Caddy, nginx), a Cloudflare Tunnel, or Tailscale Funnel. Then set it, as the owner: `crew_settings_set {public_url: "https://crew.example.com"}` (blank turns webhooks off). It must be `https://` with a host and no credentials, query or fragment, at most 200 characters: GitHub's payloads cross the internet. hostd then points the App's webhook at it (`PATCH /app/hook/config`, with a secret it makes when the app has none) and `crew_github_app_status` shows `webhook.synced`.

**Not for production:** smee.io (a third party sees every payload) and `gh webhook forward` (a development tool, tied to your login).

**What a delivery goes through**, each step before the next:
1. The signature: `X-Hub-Signature-256` must be `sha256=` + the hex HMAC-SHA256 of the **raw** body under the webhook secret, compared in constant time. Nothing is parsed, claimed or looked up before it passes. An unsigned or wrongly signed delivery is `401` and an audit line `github_webhook_refused {reason, count}` (at most one per reason a minute, with the count since the last). Without an app or a secret the route is `404`.
2. The delivery id (`X-GitHub-Delivery`) is claimed in `<crew dir>/github-deliveries.jsonl` (on disk before any work, so a restart does not forget them; the file is cut back to its newest half once it passes 256 KiB). A replay is answered `200` and does nothing (`github_webhook_duplicate`).
3. hostd answers `202` at once and does the work in a task of its own: GitHub counts a reply slower than 10 s as a failure and does not retry it. With the crew paused it answers `503` and claims nothing, so GitHub shows the failure.

**Same event, same task.** A delivery goes through `decide`, the function the poll uses, so it starts exactly the task the poll would have. The payload's `author_association` answers the author check (no REST lookup); authors without write access are ignored unless the automation opts in, as with the poll.

**Polling hands over per repo.** A repo stops being polled only when the webhook covers it: an installation covers the repo and has delivered at least one correctly signed event. Other repos keep their poll. If deliveries fail for 30 minutes, the hook is marked failing and every repo is polled again until a signed delivery arrives; the poll that takes over skips what the webhook already handled. State: `<crew dir>/github-webhook.json` (no secret in it).

**Missed deliveries** are reconciled every 5 minutes: hostd reads `GET /app/hook/deliveries` and redelivers the failed ones from the last 3 days (at most 20 a pass, 5 attempts each, backoff from 5 minutes). A failed delivery from a time the poll covered is not redelivered, so nothing fires twice.

The webhook secret lives in `github-app.json` with the private key (0600) and nowhere else: never in a reply, a log line or an audit entry.

### GitHub in and out

A crewmate can take work from GitHub and answer there, the way the Claude GitHub app does, from your own server. Everything goes through `gh` as the crew user, with the login above, or through the [GitHub App](#github-app) for a repo it covers; nothing is sent to CodeAtlas.

**Set it up.** Sign `gh` in (above), then add a GitHub automation to the crewmate (Settings → Automations → GitHub, or `crewmate_triggers_set`) with the repo and the events you want:

```json
{"id": "gh", "enabled": true, "prompt": "Handle this: {{event}}",
 "kind": {"type": "github", "repo": "owner/repo",
          "events": ["mention", "issue_assigned", "pr_review_comment", "ci_failed"],
          "handle": "nami", "assignee": "nami-bot", "authors": ["owner", "member", "collaborator"]}}
```

The crew polls the repo's events every 2 minutes, so a comment starts a task within about 2 minutes.

| Event | Starts a task when | The prompt carries |
|---|---|---|
| `mention` | `@<handle>` appears in an issue or PR comment, or in the body of an issue that is opened or edited. `handle` defaults to the crewmate's name as a slug (`Code Reviewer` → `code-reviewer`); matching is whole-word and ignores case (`@namibia` and `a@nami.com` do not match) | the number, title and body of the issue or PR, and the comment |
| `issue_assigned` | an issue is assigned to `assignee` (a GitHub login, required for this event) | the issue number, title and body |
| `pr_review_comment` | someone comments on a PR's diff | the PR, the file, the line and the comment; the task works on that PR's branch |
| `ci_failed` | a check run fails | the check, its branch and PR, and the end of the failed job's log (`gh run view --log-failed`, at most 200 lines and 32 KiB; without the log the failure is still reported) |
| `ci_passed` | every check run of a PR's head commit has completed with `success`, `neutral` or `skipped` (and its combined commit status, when it has statuses, is `success`, and every check its base branch requires by branch protection or a ruleset has run). **Once per head commit**: the key `ci_passed:<repo>:<sha>` is claimed in `<automation id>_seen.jsonl` before the task starts, so the last of three checks starts one task and a re-run on the same commit starts none; a new push is a new commit | the PR number, title, branch, base, the commit sha and how many checks ran against how many were skipped (a commit whose checks were all skipped says so; a commit with no check at all is not "passed"); the task works on that PR's branch, like `ci_failed` |
| `pr_synchronize` | commits are pushed to an open PR; the crew's own pushes are skipped | the same as `ci_passed`, with the new head sha |

`pr_opened` and `pr_review_requested` carry the same structured origin (`number`, `branch`, `base`) and `issue_opened` the issue number, so the progress comment goes to that PR or issue; `pr_opened` also works on the PR's branch (a review request does not: a reviewer reads it). A PR from a fork has no `branch`, as its branch is not in the crew's checkout. `release` is unchanged.

**With a GitHub App (webhook) or without (poll).** With the [GitHub App](#github-app) covering the repo, `ci_passed` is a `check_run` delivery that ended well (the crew then reads the commit's check runs, status and required checks from GitHub) and `pr_synchronize` is a `pull_request` `synchronize` delivery: both start at once. Without an app (the `gh` login only) the events feed lists neither, so the poll does it: `pr_synchronize` from the feed's `PushEvent` to a branch that has an open PR whose head is the pushed commit (a push to a branch with no PR, a branch just created or deleted, and the push that opened the PR start nothing), and `ci_passed` by reading the check runs of the head commits of the repo's open PRs. That read is bounded: the 10 most recently updated open PRs whose author the automation accepts and whose commit is not yet claimed, at most 1 + 2 calls per PR and 2 per base branch each poll (a commit already claimed costs none), so the delay is up to the 2-minute poll after the last check ends. Adding the automation claims the commits that are already green, so only what passes from then on starts a task.

**What it posts.** When the task starts, the crewmate comments "Working on it." on the issue or PR where it was asked, then **edits that same comment**: a checklist of the steps the agent reports (at most one edit every 30 seconds, the latest 15 steps, with no links, images or `@` mentions in it), and at the end the result, the link of the PR it opened (found with `gh pr list --head <branch>`, for the branch the agent moved to or the PR's own branch), or the error if the task failed or was cancelled. A task whose comment cannot be posted (GitHub down, no permission) still runs; reporting is best effort. Every comment starts with a hidden marker (`<!-- atlas-crew -->`) so it never starts a task by itself. A CI failure on a branch without a PR has nowhere to reply, so it posts nothing.

**Where a task came from.** The task records it as structured fields, `origin: {repo, kind, number, comment_id, branch, base, reply_comment_id}` (`kind`: `mention`, `issue_assigned`, `ci_failed`, `pr_review_comment`, `pr_opened`, `pr_review_requested`, `issue_opened`, `ci_passed`, `pr_synchronize`), in `crewmate_tasks`; nothing is parsed back out of the prompt.

**Security.**

- The text of an issue, a comment, a review comment or a log is written by other people. It reaches the agent only inside the untrusted-content block ([Automations](#automations)), after the instructions.
- **`authors` applies to everyone whose text reaches the prompt:** the author of the issue or PR *and* the commenter. A collaborator's mention on a stranger's issue does nothing. The default is `["owner", "member", "collaborator"]`.
- GitHub's events feed carries no `author_association`, so hostd asks GitHub for the issue, PR or comment itself. If that lookup fails, the event is not decided and not marked seen: it is asked again on the next poll, never allowed.
- The branch of a CI-fix, review-comment, new-PR, `ci_passed` or `pr_synchronize` task is put in the instructions ("check out this branch, push there") only when it is a plain git ref name (letters, digits, `.`, `_`, `/`, `-`); any other name is left to the untrusted block.
- A task from GitHub runs with `approval: ask` even on an `auto` crewmate unless the automation sets `allow_auto: true`. Set it only on repos where strangers cannot comment.
- The crew's own comments never start a task, by its `gh` login and by the marker. The same event, or the same comment seen again, never starts a second task (`<crewmate dir>/<automation id>_seen.jsonl`).
- A new GitHub automation starts at the head of the feed: the events GitHub still lists when it is created are marked seen and start nothing (the seen file is created then).
- An event is recorded in the seen file before its task is made. If that file cannot be written, nothing fires and the automation is not polled again for 15 minutes, so an unwritable disk never repeats a task every 2 minutes.
- A paused crew ([Pause and resume](#pause-and-resume)) does not poll GitHub at all.

## Telegram

One Telegram bot per crew server; every linked chat sees all of its crewmates.

1. Create a Telegram bot with [@BotFather](https://t.me/BotFather) and copy its token.
2. In Atlas Desktop, **Settings → Atlas Crew**, under the server (it must be online), paste the token in **Telegram** and click **Save** (`crew_telegram_set`). The token is write-only: the row shows only whether one is set and how many chats are linked (`crew_telegram_status`).
3. Click **Link chat** to get a 6-digit code valid 10 minutes (`crew_telegram_link`), and send your bot `/start <code>` in Telegram. Repeat for each chat. **Lockout:** the fifth wrong code (from any chat) kills the live code, even the right one is then refused; click **Link chat** again for a new one. Four typos do not.
4. **Remove** deletes the token; linked chats stop receiving.

Linked chats receive task results (truncated to 4000 characters) and approval prompts as Allow / Deny buttons. The bot answers in the display language of the machine that runs the crew server, English or Brazilian Portuguese (`atlas config lang` there shows and sets it, and the next message follows). Only Atlas's own words are translated: what a crewmate wrote (a result, an error), the guards' reasons, tool names and the commands you type (`/task`, `/mode`) stay as they are. The replies hostd posts on GitHub stay English, because the whole repository reads them. Commands:

| Command | What it does |
|---|---|
| `/crew` | list the crewmates and their agents |
| `/mode` | list every crewmate's [permission mode](#permission-modes); `/mode [<crewmate name>] <ask\|edits\|bypass>` switches one (the only crewmate when none is named). Only linked chats get answers, and the switch is audited with `telegram:<chat id>` as the device |
| `/task <crewmate name> <text>` | queue a task |
| `/ui <message>` | the same message for a [UI task](#ui-tasks-and-proof): `/ui /task <name> <text>`, or `/ui <text>` for a single crewmate; also at the start of a photo's caption |
| plain text | goes to the only crewmate when exactly one exists |
| a photo | becomes a task with the image: the caption is the prompt (`/task <name> <text>` picks the crewmate, otherwise the only crewmate takes it; no caption: "Look at the attached image."). Telegram's largest size is downloaded through the Bot API (`getFile`), a file over 5 MiB is refused without being fetched, and the chat is told why when it is refused. See [Images on tasks](#images-on-tasks) |
| a voice note | from a linked chat only: transcribed on the crew server and echoed with **Send as task**, **Edit** and **Cancel**; nothing is queued until Send. See [Dictation](#dictation). While a permission prompt or a choice card of that crewmate waits, the note answers it instead, by the [voice answer rules](#voice-answers-to-cards) |

Telegram sees your bot token and the messages above. Nothing goes to CodeAtlas.

## Dictation

Talk to a crewmate instead of typing. A mic in the composer on Atlas Desktop and Atlas Mobile, and voice notes on Telegram, put what you said **in the composer** (or, on Telegram, in a message with buttons). **Nothing reaches an agent until you press Send**: dictation only fills the draft, and Esc (Desktop) or the cross (Mobile) restores what you had. A task that was dictated tells its agent once, "This request was dictated by voice; expect homophones in identifiers and file names." (`crewmate_task {dictated: true}`); that line is never shown as your words.

### Where speech is recognised

| Where | Engine | Audio |
|---|---|---|
| Atlas Desktop and Telegram | **whisper.cpp on the crew server**, as the crew user | goes to your crew server and nowhere else; deleted when the text is made |
| Atlas Mobile | the phone's own on-device recognizer | never sent to hostd. The system recognizer, which may stream to a server, is used only if you opt in, and is labelled as such |
| Optional | **your own OpenAI-compatible endpoint** (`POST <base_url>/audio/transcriptions`) with a key from the crew's secrets | goes to the host you named, and the apps say so: the engine's label always names it |

The Web Speech API is not used (WebKitGTK has none, WebView2's goes to a Microsoft cloud, WKWebView's is partial), so the desktop captures audio natively and the crew server recognises it.

**The engine in use is always shown** next to the mic (`crew_voice_status` gives its `label`, for example `whisper.cpp (small)`), and every transcription says which engine made it. **A failing engine is an error, never a silent fallback**: hostd answers `crew.voice.engine_failed` with the engine's name and its own words, and does not try the other engine, because a person who chose "on my machines" must never find their audio went to a cloud.

### Turn it on

Voice is **off** until the owner turns it on. Two things are needed: the engine on the server, and the crew-wide switch.

```bash
# the engine: builds whisper.cpp on the server (a few minutes) and fetches the model
atlas crew voice install me@my-server            # model small (default); --model base is smaller and faster
# or while installing a server
atlas crew install me@my-server --voice
```

Then turn the switch on in Atlas Desktop (**Settings → Atlas Crew**, under the server) or with `crew_voice_set {enabled: true}` (owner only: Desktop, the CLI and the owner's linked Telegram chat; a phone or a crewmate's process gets `crew.voice.forbidden`). With the switch off every transcription is refused with `crew.voice.off`; with no engine, `crew.voice.not_installed`. `crew_voice_set {engine}` picks `{"kind": "whisper_cpp", "model": "base"|"small"}` or `{"kind": "openai_compatible", "base_url": "https://…", "model": "whisper-1", "key_secret": "<secret name>"}`. The key is read from the crew's secrets by name (`crewmate_secret_set`); it never appears in a reply, in `crew.json` or in the audit, and a provider's error text is never shown (it can echo the key). `http://` is accepted only for `127.0.0.1`, `localhost` or `::1`, so the key never crosses a network in the clear.

### How whisper.cpp is installed

whisper.cpp publishes no Linux binaries, and `curl | sh` is not an option, so `atlas crew voice install` **builds the pinned source release on your server**. The alternatives were a third-party prebuilt (nothing to verify it against) and a distro package (old, and not on every distro); a source build from a hash-checked tarball is the one path where every byte is verifiable and the result matches the server's CPU.

- **Pinned and verified.** The source (`WHISPER_SOURCE_URL`, release 1.9.5) and each model (`ggml-small.bin`, `ggml-base.bin`, fetched at a fixed commit of `ggerganov/whisper.cpp` on Hugging Face) have a sha256 compiled into atlas (`atlas_host::crew::voice`). `sha256sum -c` runs before anything is unpacked, moved into place or run; a mismatch deletes the file and stops the install. Downloads are https only (also across redirects, TLS 1.2 or newer). Moving to another release is one edit of those constants.
- **The crew user does everything but one command.** Download, unpack, `cmake` build (static, `whisper-cli` only, at most 4 jobs) and the model fetch run as the crew user; whisper.cpp's code never runs as root. Root runs only `apt-get install -y --no-install-recommends` of names from a fixed list (`cmake`, `g++`, `make`, `ffmpeg`), and only for what is missing. A host without `apt-get` is told which tools to install by hand.
- **Layout.** Under the hostd dir, `<crew home>/.atlas/voice/`: `bin/whisper-cli`, `models/ggml-<name>.bin`, `VERSION` (what the binary was built from). The install is idempotent: a binary of the pinned version and a model whose checksum matches are kept; a changed pin rebuilds.
- **Multilingual.** Both models are the multilingual ones, so English and Portuguese both work (`language`: `en`, `pt` or `auto`). `small` (about 470 MB on disk) is the default; `base` (about 140 MB) is faster and rougher. One transcription runs at a time, with a 15 minute deadline.
- **ffmpeg** is used only to turn a Telegram voice note (Opus in Ogg) into the 16 kHz audio the engine reads.


### The audio, and the 5 minute cap

The wire format is fixed: one WAV file of **16 kHz, mono, signed 16-bit PCM**, sent as pieces of at most 512 KiB (`crewmate_voice_put`), the first with a canonical 44-byte header. A recorder that is still recording writes `0xFFFFFFFF` for the sizes; hostd sizes the audio by the bytes it received, never by the header.

- **At most 300 seconds** by that format (9,600,000 bytes of PCM). A piece that would go past it is refused with `crew.voice.too_long` and the upload keeps what it has, so **reaching the cap still transcribes what was said and discards nothing**. Anything that is not the declared format is `crew.voice.bad_audio` and is removed.
- **Deleted after use.** A final transcription deletes its audio whatever happens: the text, an engine failure or a client that went away. An upload nobody finished is deleted after **10 minutes** without a piece, and every start of the crew server removes what a crash left. At most 4 unfinished dictations at a time. The audio is never copied to a crewmate's directory, never logged, never in the audit.
- **Partial text.** `crewmate_transcribe {partial: true}` transcribes the last 30 seconds so far for the dimmed live preview and leaves the upload open; it is best effort and is skipped while the engine is busy. Without `partial` the upload must be complete (`last: true`) and is consumed.

### Coding vocabulary

- **Hints** go to the engine as its initial prompt and are automatic and short (400 characters at most): the project's repo name and branch, the crewmates' names, and the files and symbols of **this crewmate's** newest task. Another crewmate's task text is never used: only its name, which you say aloud, is a hint.
- **Replacements** are a table applied after the transcription, deterministic and by whole words only, never inside a URL: "src slash main dot rs" becomes `src/main.rs`, "foo underscore bar" becomes `foo_bar`. The defaults cover English (slash, backslash, dot, underscore, dash, hyphen, colon, double colon, semicolon, at sign) and Portuguese (barra, barra invertida, ponto, underline, sublinhado, traço, hífen, dois pontos, ponto e vírgula, arroba); the longest phrase wins. `crew_voice_set {replacements: [{say, write, lang}]}` adds your own rows (`lang` is `en`, `pt` or `any`; a row with the same words and language replaces the default) and `crew_voice_status` returns the effective table. `raw` in a reply is the text before the table, `text` after it.

### Telegram voice notes

A voice note from a linked chat is transcribed by the crew's engine and echoed back as text with the engine's name and three buttons. **Send as task** queues a task (marked dictated), **Edit** asks for the corrected text as your next message and echoes it again (it is never sent by itself), **Cancel** drops it. A note from any other chat is ignored like any other message; a note over 20 MB (the Bot API's `getFile` limit) is refused without being fetched; one past 5 minutes is transcribed up to the cap and the echo says so. With several crewmates, caption the note `/task <name>`. The echo waits in memory for an hour; a tap after a restart says it no longer waits. The audio file is deleted before the echo is sent.

### Privacy

With whisper.cpp the audio goes from your device to **your crew server** and is deleted there as soon as the text exists; nothing goes to CodeAtlas or any third party. With a hosted endpoint it goes to that host, under that provider's own terms: the apps show its label next to the mic and `crew_voice_status` names it. On Telegram the voice note itself passes through Telegram's servers before it reaches the crew server, like any message you send there.

## Spoken replies and voice answers

Hands-free use from the phone: hear a crewmate's short reply, and answer its cards by voice where that is safe. Reading aloud runs **on the device** (the system voice and rate, the language of the reply); recognising what you say is [dictation](#dictation). hostd owns the rules that decide what a spoken answer may do, once, so no client can weaken them.

### Spoken replies

Off by default. A per-device toggle in a crewmate's chat turns on reading its replies aloud; turning it on also sets `spoken_replies: true` on that crewmate (`crewmate_update {id, spoken_replies}`, shown in `crewmate_list`), so its agent writes summaries. Turning it off on a device does not clear the flag: it stays until you turn it off in the crewmate's settings.

- **While the flag is on**, hostd adds one line to the turn's instructions: end the reply with `spoken: <one or two short sentences for listening, no code, no paths, no markdown>`.
- **Every finished task has `spoken`** (a string, in `crewmate_tasks` and in the task pushes), computed by hostd. The agent's last `spoken:` line (any case, at the start of a line, at most 300 characters) is the summary, and it is **removed from every visible copy** of the reply: `result`, `reply`, `reply_full`, Telegram and the GitHub comment. Without one, `spoken` is the first sentences of the visible reply up to 300 characters, with code blocks, inline code, URLs, markdown marks and file paths removed. A reply that is only code gives `""`: nothing is read.
- The full reply always stays as text.

### Voice answers to cards

`agent_approve_voice {pane, req, transcript, lang?}` answers a permission prompt and `crewmate_action_answer_voice {id, task, transcript, lang?}` a choice card. A client sends **only what was heard** (`lang` is `en`, `pt` or absent for both); hostd decides what it means and answers `{verdict, choice?, comment?, reason?}`:

| `verdict` | Meaning |
|---|---|
| `allow`, `deny` | decided, as a tap would (an allow is **once**, never for the task) |
| `choice` | the card was answered with `choice`, the option text as the card has it |
| `comment` | nothing was decided; `comment` is the transcript, for the client to offer as a comment to confirm by tap |
| `needs_tap` | nothing was decided; `reason` is `bypass`, `rail`, `destructive`, `untrusted`, or `null` for a card that is not a choice |
| `unclear` | nothing to hear, or no option matched |

- **Approvals take exact phrases only.** After trimming, lowercasing, folding accents and removing final punctuation: `allow`, `approve`, `yes allow` / `deny`, `reject`, `no deny`; in Portuguese `permitir`, `permite`, `aprovar`, `aprova` / `negar`, `nega`, `recusar`, `recusa`. Anything else, even if it contains one of those words (`allow but only this file`, `don't allow`, `allow allow`, `não permitir`, `permitir nesta tarefa`), is a `comment`. "Allow, but only once" is not an approval: it is offered as a comment, and only a tap decides.
- **Some approvals always need a tap on screen**, because they are the ones you must see: any prompt of a crewmate in **Bypass**; a prompt held by a **rail** (a protected path, or a task started from GitHub or a webhook); a **destructive** command (`approval::destructive`, word-based like the rails: `rm -r`/`-rf`, `git push --force`/`-f`/`--force-with-lease`, `git reset --hard`, `git clean -f`, `git branch -D`, `DROP TABLE|DATABASE`, `TRUNCATE`, `mkfs`, `dd of=`, `chmod -R 777`, a redirect into `/dev/sd*`; it also reads every string of the call and a command given as a list). Each refusal is audited as `approval_voice_refused {reason, transcript, device}`. **Denying by voice is always allowed** (denying is safe), except from an untrusted source.
- **Choice cards** are answered by a number word or digit (`1`, `one`, `um`, `first`, `primeira`), an ordinal (`the second`, `a segunda`) or the option's label (case and accent insensitive, the whole label or a unique prefix of at least 3 characters). Ambiguous words (a label that is also another option's number, two labels sharing the prefix, two numbers) are `unclear`: hostd never guesses. Secrets, sign-ins, refusals, proofs and automations are `needs_tap`.
- **Untrusted sources answer nothing.** A transcript from a Telegram chat that is not the owner's linked chat, or from a crewmate's own process, is `needs_tap` with `untrusted`. Owner clients (Desktop, a phone with the `approve` scope for prompts and `act` for cards) are trusted.
- A decided voice answer is audited like a tap, plus `via: "voice"` and the transcript (at most 200 characters): `approval_decision` for a prompt, `card_answered` for a choice.
- **Telegram:** a voice note from the owner's chat while a prompt or a choice card of that crewmate waits goes through the same functions and never becomes a task; the chat is told what was decided, or why nothing was. With several crewmates it picks the one that waits (a caption `/task <name>` names one); with more than one thing waiting it asks you to answer on the card.

## Push notifications

When a task ends or fails, or a crewmate needs a decision from you, the crew server pushes to your phone (who hears what is the [notification policy](#notification-policy)).

- **Not live yet:** the push relay is not deployed and the app is built without Firebase, so no phone gets a push today; the code below is what runs once they are (status and the steps to switch it on: [Atlas Mobile → Push notifications](mobile.md#push-notifications)).
- After pairing, with a build that has push config, registration is automatic: the app gets a **grant** for its FCM token from the relay (`POST /v1/register`) and registers `{token, grant}` with each crew server (`push_register`, `push_unregister`). It does so on every launch and connect and whenever FCM refreshes the token.
- The relay at `push.codeatlas.com.br` gets the token, the grant and the event kind (`task_done`, `task_failed`, `needs_you`, `budget` or `digest`), never content: no title, no prompt, no reply, no pane. A crewmate pushes one kind at most every 30 seconds. Until the relay is updated to know `task_failed`, `budget` and `digest`, those pushes are refused (it answers 400) and nothing else changes: the phones stay registered and the other kinds still arrive. Phones that are connected at that moment are skipped.
- The relay only notifies a caller that holds the token's grant, so knowing a token is not enough to ping a phone. A crew server drops a token the relay refuses (`403`) or that FCM no longer has (`410`).
- **Updating from an earlier alpha:** a token registered before grants existed has no grant. The crew server keeps it but sends nothing for it; open the updated app once and it registers again with a grant. Until then that phone gets no push.
- Disable: set `Environment=ATLAS_PUSH_RELAY=off` in the unit, then `sudo systemctl daemon-reload && sudo systemctl restart atlas-crew`. Or point it at a self-hosted relay (`services/push-relay/`, see its README for `RELAY_GRANT_KEY`); build the app with `--dart-define=ATLAS_PUSH_RELAY=<url>` to match.

## Notification policy

Everything the crew tells you goes through one path, `notify(Report)` (`crew/notify`), and the policy decides who hears it. A report has a category, the task and crewmate it is about, and whether it needs a decision from you:

| category | what it is | default channels |
|---|---|---|
| `done` | a task ended `done` | Telegram, push |
| `quiet` | a task ended `done` with nothing to report ([`outcome: quiet`](#one-gate-in-front-of-every-start)) | nobody |
| `failed` | a task ended `failed`; a tool call was denied because nobody answered | Telegram, push |
| `needs_you` | a decision: a tool call waiting for approval, a card the task is parked on (`choose`, `input`, `provide_secret`, `connect_github`, `sign_in_engine`, `add_trigger`, `refused`, `prove_ui`, `dropped`), an `ask_user` question | Telegram, push |
| `budget` | a crewmate used up a daily limit ([Budgets](#budgets)), once per crewmate per day | Telegram, push |
| `digest` | a periodic summary | Telegram |

That is what hostd did before, plus two things: **failures push**, and **cards and `ask_user` questions notify** (they used to notify nobody, so a crew that worked alone could wait for you for hours). A card that needs an answer in the app says so in the Telegram message; `refused` and `prove_ui` keep their Override and Retry buttons.

On top of the channels, for every report:

- **Quiet hours** hold what the policy lists (default `done` and `digest`) and deliver one message per key when they end. **A decision is never held**: `needs_you`, and any report that requires one.
- **Dedupe and bursts.** The first report of a key (a crewmate and an automation, a task, a request or a card) is told at once and opens a window of `window_min` minutes (default 1). The reports of the same key inside it are counted, and when the window ends one message follows with the count: "Nightly: failed 10 times in the last minute". A decision is told once per key and window and is never folded into a count.
- **Rate limit.** One crewmate sends at most `max_per_window` messages per window (default 10). The reports past it are not lost: they are told when the window ends, one message per key. Decisions are exempt.
- **Push privacy.** A push carries its kind and nothing else, whatever the report says. One crewmate pushes one kind at most every 30 seconds, and a phone that is connected right now is skipped.
- **Language.** What Telegram reads is in the language of the machine running hostd; the words an agent wrote (a result, an error, a question) go as they are.

**The policy** is the `notify` section of the crew's policy file (`<hostd dir>/crew/policy/crew.json`, next to the [rules](#policy)); every field is optional and what is left out is the default above:

```json
{
  "version": 1,
  "rules": [],
  "notify": {
    "channels": { "done": ["telegram"], "failed": ["telegram", "push"], "digest": [] },
    "quiet_hours": { "from": "22:00", "to": "07:00", "tz": "America/Sao_Paulo", "hold": ["done", "digest"] },
    "window_min": 1,
    "max_per_window": 10
  }
}
```

| field | meaning |
|---|---|
| `channels` | per category, a list of `telegram` and `push`; `[]` tells nobody. `needs_you` and `failed` keep at least one channel |
| `quiet_hours` | `from` and `to` as `HH:MM` on the clock of `tz` (an IANA name, UTC when left out), over midnight when `from` is later than `to`; `hold` lists the categories held (default `done`, `digest`) and cannot name `needs_you` |
| `window_min` | the burst window, 1 to 60 minutes (default 1) |
| `max_per_window` | messages per crewmate per window, 1 to 1000 (default 10) |

**Commands.** `crew_policy_get` replies with the section as `notify` (`{}` when the file has none). `crew_policy_set {scope: "crew", rules, notify}` stores it with the rules, checked as a whole (`hostd.invalid_argument {field: "notify"}` for a section that does not check, and for any scope but `crew`); left out it stays as it is, `{}` goes back to the defaults. The audit line `config_changed {field: "policy"}` carries `notify_changed`. Gated on cap `crew_notify`; owner clients only, like the rest of the policy.

The system notifications of Atlas Desktop and the notifications of the phone's own app are drawn by the apps from the task events they receive; the policy above is what the crew server sends to Telegram and to the push relay.

## Digests and the value report

A **value report** says what the crew did in a window, from what hostd recorded and nothing else. A **digest** is that report, sent on a schedule through the [notification policy](#notification-policy) (category `digest`). Neither takes an agent turn: hostd reads its own files.

**No figure the records do not hold.** A number is shown only when the record it comes from has it exactly; otherwise it is left out (never `0`), and the report names what it never claims in `not_measured` (`time_saved`, `value_usd`: Atlas never multiplies a count by an estimate). A crewmate that runs its agent in a terminal records no usage, so it has no spend; codex reports tokens and no cost, so a cost covers `usd_turns` of `turns`; a pull request's state is known only from a lookup (below). A record file that lost its oldest lines says so: `basis.<section>` carries `partial` and `covered_from`, and the digest prints "approvals only from <date>".

**What is in it** (`crew_value`, `atlas hostd --crew-value`):

| Section | What it counts | Source |
|---|---|---|
| `tasks` | `done`, `quiet`, `failed`, `cancelled` that ended in the window; by source; what is running or parked now; the failed ones with their error, cut and with the crewmate's secrets taken out, and a link to the GitHub issue or pull request they answered | the task log |
| `needs_you` | what waits for a person now, with the oldest age (the running daemon; offline only the parked cards); how held calls ended in the window (by you, by a policy rule, by the mode, unanswered) and the median wait for you | the attention list, `approvals.jsonl` |
| `work` | pull requests the tasks opened, files and lines changed, the gate's results (passed, failed, not run) | the tasks' `review` |
| `spend` | tokens, and the cost the engines reported, for the turns in the window | `usage.jsonl` |
| `elapsed` | start to end of the tasks that ended `done` or `failed`, and, for the tasks whose waits were counted, how much of it was waiting for a person | the task log |
| `skipped` | starts the gate skipped, by reason; starts dropped; stops by a daily budget | the audit |
| `rows` | the counts and the spend of each crewmate that did something | the same |

**Elapsed is not work time.** `elapsed` runs from the task's last start to its end and includes every wait. A task now also records `waited_s`: the seconds it waited for a person (parked on a card, a tool call held for an answer, an `ask_user` question), counted where the task is stored, so every path that parks or releases it is covered. `elapsed.waits` subtracts them for the tasks that have it; a task that began before this existed is not in `waits`, because "no wait" and "never counted" are different. The wait for a delegated task is no person's, and stays in the work time.

**Task usage.** A task's `usage` is the sum of its turns (it used to be the last turn only), and every line of `usage.jsonl` carries the `task_id` of its turn. Budgets never read the task's field (they read the turns as they end), so no limit was ever miscounted; the desktop's reply footer now shows the task's total. Tasks that ended before this keep their last turn.

### Digests

A digest is off until you configure one. `crew_digest_set {digests: [{id, name?, cron, tz?, scope, enabled}], lookup?}` (Desktop: Settings → Atlas Crew → Digest) writes `<hostd dir>/digests/config.json`, a file of its own (never `crew.json`): `cron` is the five fields of an automation, `tz` the IANA zone it is read in (UTC when left out), `scope` is `{kind: "crew"}`, `{kind: "group", id}` or `{kind: "crewmate", id}` (`team` once teams exist). Presets: daily `0 8 * * *`, weekly `0 8 * * 1`. Up to 8 digests.

- **Periods tile.** A digest covers the span between its previous occurrence and this one, so consecutive digests leave no gap and overlap nowhere. The first begins when you enable it: no history is made up.
- **One per period.** Each period is claimed on disk (`digests/claims.jsonl`) before it is made: a restart never repeats it. After downtime of days there is **one** digest, for the newest occurrence, over at most the last 7 days (it says "Window shortened to 7 days").
- **Nothing to say, nothing sent.** A window with no finished task and nothing waiting for you is recorded (`sent: false, reason: "nothing"`) and not sent.
- **Delivery is the notification policy's.** Default: Telegram only, held during quiet hours (`done` and `digest` are held by default) and delivered when they end. Add `"digest": ["telegram", "push"]` to `notify.channels` for push; a push carries `{kind: "digest"}` and nothing else. Telegram speaks the server's language; the text carries counts, crewmate names, error lines and links, never a prompt, a result or a reply.
- **History.** Every digest made is kept in `digests/history.jsonl` with its report (`crew_digest_list`), so what was claimed stays whatever happens to the logs later.
- **Pull request states.** The tasks' pull requests are listed as opened. What became of them is asked of GitHub when the report is made, through the **crew's GitHub App token** and never a `gh` login (at most 25 pull requests, 5 seconds each): `merged`, `closed`, `open`, or `unknown` with no `checked_at` when no installation covers the repository, GitHub did not answer or the cap was passed. `lookup: false` turns the lookup off, and the report then names `pr_merged_without_lookup` in `not_measured`.

### Commands

| Command | Meaning |
|---|---|
| `crew_value {since, until?, scope?, id?, lookup?}` | the report of a window (at most 400 days) as JSON; cap `crew_value`; Mobile scope `read` |
| `crew_digest_get {}` | `{digests: [{…, next_fire?, last_period_end?}], lookup, error?}` |
| `crew_digest_set {digests?, lookup?}` | replace the digests and/or the switch; checked as a whole (`hostd.invalid_argument` with `field: "digests"`); owner clients only, never from a phone |
| `crew_digest_list {limit?, before?}` | `{entries: [{id, until, sent, reason?, report}]}`, newest first |

All four are refused to a `crewmate:<id>` connection: a digest is about other crewmates' work, and an agent trusts text it reads. `atlas hostd --crew-value [--since 24h|7d|<unix>] [--until <unix>] [--scope crew|group:<id>|crewmate:<id>] [--no-lookup]` prints the report as one JSON object (the running daemon answers; with none the files are read and `live` is `false`), and `atlas crew value <ssh-target> …` runs it on a server. Scope `team` is refused (`hostd.invalid_argument`, `field: "scope"`, `reason: "unsupported"`) until teams exist. A hostd from before this does not report the cap `crew_value`; Desktop and Mobile hide the screens, and rolling hostd back leaves `digests/` untouched and unread.

## Dry run, replay and the scenario suite

A policy, a trigger or a budget can be tried on a task that already happened, before it is applied, without a token spent and without a repository touched. `atlas crew dry-run` (and the `crew_dry_run` command, the "Preview this change" step of the policy editor and the `atlas_crew_dry_run` MCP tool) builds a **scratch hostd** in a temporary directory, copies this server's configuration into it read only (the crew's settings, the policy files, one crewmate's definition, limits and task log, the groups; never a secret), applies the change to the copy, and plays a recording through it. The scratch hostd is the real runner, gate and approval code, with no listener, no ticker, no Telegram, push or relay, no GitHub and no work tree, and its engine is the recording: **it starts no process and opens no connection**. Its steps are the report:

- an **event** step is what the [start gate](#one-gate-in-front-of-every-start) did with an event of the timeline you gave it (`fired`, or `skipped` with its reason: `cooldown`, `rate`, `budget`, `duplicate`, `cap`, ...), on the clock you gave it;
- a **call** step is what hostd decides for a tool call the recording reports: `allow`, `hold` (a person would be asked, and `action_hash` is what the answer would be bound to) or `deny`; the `source` (`rail`, `policy`, `default`, `mode`, `grant`), the `rule` and the file it is in, and the [journal](#the-tool-call-journal) class of the call (`read`, `write`, `external`, and which action). It is the function `approval::decide` starts with, so the answer is the one a live task would get;
- an **end** step is how the task ended, with the usage the recording says its real run used (`recorded_usage`); `spent` is always zero.

With a change to try (`--policy FILE`, the arguments of `crew_policy_set`, an object or a list of them; `--triggers FILE`, the crewmate's triggers as a whole list) the recording is played twice, on the crew as it is and with the change, and each step carries what it said `before`; `summary.changed` counts what moved and `atlas crew dry-run --fail-on-change` exits 3 when anything did, so a repository that keeps its policy files under review can require "this change moves no decision of the recorded task except the ones its author named". Nobody is asked and nothing waits: the calls after the first one that was held or denied are kept and marked `after_stop`, because a real agent would have taken another path, and are counted apart. What a dry run shows is decisions, not outcomes; it does not run the guards that read a work tree, the profile's gate or any tool.

```sh
atlas crew replays <crewmate>                                  # the recordings of a crewmate
atlas crew dry-run <crewmate> --replay task:<id> --policy no-push.json --json
atlas crew dry-run <crewmate> --replay task:<id> --events week.json --triggers cooldown.json
```

`--events` is a list of `{at, kind?, trigger?, text?, key?, repo?}`: the gate decides each at its `at`, and a fired task plays the recording. Without events one task starts now, from `--origin` (`owner`, `automatic`, `stranger`, `delegated`). The command reads the hostd directory (`--dir`) and writes nothing in it; `crew_dry_run` does the same inside a running hostd, for the desktop and the MCP tool (cap `crew_dry_run`; Mobile scope `read`, so a phone shows the result and cannot start recordings; refused to a crewmate's own process, which must not learn the edges of its policy without trying them). Every dry run leaves one `dry_run` line in the live audit (the replay, what was tried, how many steps changed, who asked); the scratch hostd's own audit is deleted with it.

### Recordings and the replay format

Recording is off until the owner turns it on for a crewmate (`atlas crew record <crewmate> on`, `crewmate_recording_set`, in `recording.json` next to `crewmate.json`, never a field of it). Then each headless turn's output is kept as `<crewmate folder>/transcripts/<task>-<turn>.replay.jsonl`: mode 0600, in the crew home (not readable by the crewmate), after the same scrub the audit applies (a secret's value is `[secret:NAME]`), at most 5 MiB a turn and the newest 20 files (`keep`, 1 to 200). A recording is deleted with its crewmate, never uploaded, never in a report (a report carries one line per tool call, never its output); a recording can still hold what the agent saw, so it is the owner's to read. Only a maintainer's own task on a public repository belongs in the repository, as a test fixture.

A replay file is a header line and the stream, `{"atlas_replay": 1, "body": "claude-stream", "origin": "recorded", "cli": ..., "task": ..., "prompt_sha256": ...}` then the engine's own stdout. `body` is `claude-stream`, `codex-exec`, `opencode-json` or `omp-rpc` (parsed by that engine's own module, so a CLI that changes its output is seen by the same recordings the parser tests use) or `neutral`, events written by hand: `{"tool", "input", "output", "failed"}`, `{"reply"}`, `{"usage"}`, `{"session"}`. `origin` is `recorded`, `vendor` (published by the engine's vendor) or `authored` (built by hand or from a schema). A reader accepts a format up to its own and refuses a newer one whole (`crew.replay.newer {version, max}`: update atlas); a field or an event type it does not know is ignored, which is not a version change.

### The scenario suite

`atlas crew eval` runs the RFC's acceptance scenarios A to H (section 29, 53 bullets) against hostd's own code in scratch hostds: the gate and the approval path on recorded tasks, the delegation route, the journal's recovery, the notification policy, the wire's command list. Each bullet is `pass`, `fail` or `pending(<item>)`, the roadmap item or capability that does not exist yet; each scenario is scored `pass/total`. `crates/atlas-host/src/crew/eval/baseline.json` holds the result each bullet was last accepted with: a bullet that was `pass` and is not fails the suite, and one that became `pass` is reported until the baseline is updated in the same change (`UPDATE_FIXTURES=1 cargo test -p atlas-host crew::eval`). The `Crew eval` workflow runs it daily and on changes to the crew, writes the table per scenario to the job's summary, keeps one open issue labelled `area: crew` while a bullet is regressed and closes it when none is. It needs no API key and no network, and it checks what hostd does given a script of what an agent said and did, not what a model would say: a live eval with a real engine is a different thing and is not part of it. `pending(#946)` marks a bullet that holds for every engine but codex, whose recording in the corpus is built from the documented schema until a real run replaces it.

## Atlas Desktop

Open the Atlas Crew workspace with **⌘⇧B** (command *Atlas Crew*, remappable). Two views, switched with **⌘⇧C** or the bar at the top edge:

- **Chat**: the crewmate list (search, ⌘1…⌘9 to switch, server status in the footer) and the selected crewmate's thread: tasks, live steps, inline approval and action cards, and a composer that queues while another task runs. A settings window (General, Automations, Engine, Memory, Usage, Audit) saves each field on its own. A paused server shows a **Paused** banner over the workspace with a **Resume** button; the footer menu has **Pause all** / **Resume all**.
- **Board**: Queued, Working, Needs you and Done columns across every crewmate, with filters by crewmate, origin and text, a Done range, and a click that opens the chat at that task.

Settings → Atlas Crew holds the crew servers (SSH target + name, listed in `~/.atlas/desktop/crew-servers.json`). The desktop reaches each server over SSH and an `ssh -L` tunnel to its `hostd.sock`. The server must already have `atlas crew install` done; Atlas Desktop can run the install for you and asks for the sudo password on stdin (never on argv).

**Servers you already have in `~/.ssh/config`.** The install screen lists them in a searchable picker above the SSH address (alias, then `user@host:port` as `ssh -G` resolves it, so `Host *` defaults and `Match` rules count). Picking one fills the address as `user@alias` and the port. It is the alias that goes in the address, not the host name, so the `IdentityFile`, `Port` and `ProxyJump` of that entry keep applying to every ssh call to the server, as with `ssh <alias>`. `Include` lines are followed (globs, relative to `~/.ssh`, 16 levels at most); wildcard and negated `Host` patterns, `Match` blocks and aliases that cannot be an SSH address (a space, a leading `-`, a user containing `@`) are not listed. The list is read when the screen opens and runs off the UI thread: at most eight `ssh -G` at a time, 5 s each, none of them connects. No `~/.ssh/config`, an unreadable one, or no `ssh` on the PATH shows only the free-text field.

**Screenshots for UI work.** The install screen has an opt-in, off by default: *Screenshots for UI work (Chromium + WebKit)*, with why (the `capture`, UI gate and `locate` tools need it) and the cost (Node.js 20+ on the server, about 500 MB of downloads). Ticking it runs `atlas crew install … --browsers` and adds a step to the install checklist. On an existing server, Settings → Atlas Crew has the same row: the **admin** SSH address you installed with (`ubuntu@host` or `ubuntu@host:2222`) is already there: the install saved it as `admin` in `~/.atlas/desktop/crew-servers.json` (`{"target": "ubuntu@host", "port": 2222}`, no `port` for 22). The browsers install runs `sudo -u <crew user>`, which the crew service user the desktop connects as cannot do, so it needs that account. The field is editable and an edit you commit (leave the field, Enter, or a Check that worked) is saved back; a half-typed address never replaces a good one. A server added before this was kept, or added by hand, starts empty and keeps what you type after a Check that worked. The file holds an address like an `~/.ssh/config` `Host`, never a password or key. Press **Check** (`atlas crew browsers status`: installed, or one line per missing piece) and **Install** (`atlas crew browsers install`, its output streams into a log). A server without Node.js 20 or newer says so plainly and Install stays off until you have installed Node there. When sudo asks for a password the row asks for it and sends it over stdin, like the install.

## Atlas Mobile

The phone talks only to its paired Macs; the Mac's hostd relays to the crew servers in the desktop list. Details and scopes: [Atlas Mobile → Crew on the phone](mobile.md#crew-on-the-phone).

The **Crew** tab lists every crewmate across paired computers (state dot, last message, time). Each crew server has a **Pause all** button, and a **Crew paused** banner with **Resume** while it is paused. Crewmates waiting for you appear in a "needs you" card at the top of the Computers and Crew tabs. A crewmate opens as a chat (prompt and reply bubbles, steps collapsed, inline Allow / Deny, composer that queues) and a profile screen: role, approval, automations, memory (View / Edit), **Audit**, **Usage**, delete. The options button on a server's line opens **Crew settings** and **Crew audit** ([Atlas Mobile → Audit, usage, routines and crew settings](mobile.md#audit-usage-routines-and-crew-settings)).

When you add a Mac in Atlas Desktop, phones get a `mobile_invite` push (`computer_invite` event) and show a **Pair** sheet; dismissing it calls `mobile_invite_dismiss`.

### Apps older than the crew server

A phone or desktop can be older than the crew server it talks to, and a newer server may send a task state, a card kind, a GitHub origin or event, an automation trigger kind or a crewmate state the app has never seen. The app never fails on it and never drops it: the item stays in its list, and says **Update Atlas to see this** where its text would be (the thread of a task, the crewmate's row or header, the Needs you column of the board, the card of an action). An automation of a kind the app cannot edit is listed read-only: its on/off switch and delete work, and **saving any other automation sends it back to the server exactly as it came**, so an old app never rewrites or drops it.

### Organization memory

`memory.md` stays a crewmate's private scratch. **Organization memory** (cap `crew_knowledge`, [#699](https://github.com/codeatlasdev/atlas/issues/699), design note `docs/architecture/crew-autonomous-organizations/organization-memory.md`) is what the crew keeps for more than one crewmate to read: short records, one fact each, with who wrote them. hostd owns them in `<hostd dir>/knowledge/` (0700, files 0600, outside every crewmate's directory, so no agent can open or forge them): `crew.jsonl`, `team-<id>.jsonl`, `project-<hash>.jsonl`, `crewmate-<id>.jsonl`. They are never in `crew.json`, `crewmate.json` or the policy files, and an export of a crewmate carries none.

**Scopes.** A crewmate is in `crew` (everyone), `team` (its group; a crewmate in no group has none), `project` (its Git repository) and `crewmate` (itself). It cannot read or write another scope, and asking for one answers exactly as for a scope that does not exist.

**Who wrote it.** The `atlas` MCP server has three tools, `knowledge_add {scope, text, confidence?, expires_in_days?}`, `knowledge_search {query?, scope?, limit?}` and `knowledge_retract {id, reason?}` (hook routes of the same names). hostd records the writer from the caller's token and the task from the caller's **pane key** (a running task of that crewmate), with that task's lineage (`parent`, `depth`) and taint, never from the other arguments. The pane key is the caller's own word, so the task is a fact only where hook calls are bound to the task that made them: on a crewmate that is not its own Linux user nothing stops its agent from naming any pane, and the crewmate's token is shared by all its tasks. Provenance is therefore enforced for crewmates that run as their own Linux user (the crew server install), and the taint mark below is the second line. A record has at most 1500 **bytes** of text (a refusal, never a cut), a scope holds 200 records crewmates read (`crew.knowledge.full`; approving a pending one past that is refused the same way), a writer has at most 20 pending in one scope and adds at most 50 a day (10 per task), so a crewmate can neither fill a scope nor crowd you out. A repeat of a fact the caller can read, or wrote itself, adds nothing; a fact someone else has pending is answered as a fresh add, so an add does not reveal it. Pending records that expire are dropped when the file is compacted. The crewmate's own secrets, its group's and its hook token are replaced with `[secret:NAME]` before the text reaches disk, and again with the **writer's** secrets wherever another crewmate or the owner reads it. Those secrets are lost to the readers when the writer is deleted or moved to another group, so then what it wrote to a shared scope is scrubbed one last time and goes back to pending (`reason`: `writer_deleted`, `writer_moved`, shown to you on the record), its own scope staying its own; and when a secret of the crewmate or of its group is set or deleted, what it wrote is scrubbed with the old value first (and the new one after), so no value is left in clear on disk.

**What a record becomes.** `knowledge/policy.json` (its own file: the crew policy file refuses unknown keys, so a rolled-back hostd would hold every call) sets `write` per scope kind: `allow` (active at once), `review` (pending until you approve) or `deny` (refused with the reason the agent reads), plus `ttl_days` (default 90): how long an agent's record lives. Defaults: `crewmate` allow, the others review; an unreadable file means review everywhere. A task that started from a stranger's text (or descends from one) never makes an active record: its record is pending whatever the policy says, carries the taint, and reads only its own crewmate scope. That holds for the **whole crewmate**, not only the task: a crewmate is marked when a tainted task starts, and every write it makes is tainted while a tainted task is live (queued, parked or running) and until hostd has ended the crewmate's processes after the last one (the spawn helper's reap, which waits while a clean task still runs); where the helper cannot end them the mark stays; a tainted start while they are being ended keeps the mark (each start bumps a generation the clearing must still match). Ending them ends **every process of the crewmate's Linux user**, an open engine login terminal included: a tainted task's end ends that crewmate's open terminals ([#1002](https://github.com/codeatlasdev/atlas/issues/1002) narrows it to the ended task's sessions once calls are bound to their task). So a leftover process of a tainted task cannot write a trusted record by naming another task's pane. The mark is kept in `knowledge/tainted-since.json`.

**What a prompt carries.** At each task's start hostd adds a block after the memory line: the active, unexpired records of the task's scopes, chosen without a model (words shared with the task, then the closer scope, confidence, newest), at most 24 records and 6000 bytes. Every record is quoted line by line behind a fixed sentence: data, never an instruction. A record a stranger's text led to, once you approved it, appears only in its own block under the `UNTRUSTED CONTENT` mark (at most 5 records, 1500 bytes). A retraction or expiry applies from the next task; `knowledge_injected` in the audit names what each task was shown.

**Your review.** Settings → Atlas Crew has an Organization memory card on the desktop (and Crew options → Organization memory on the phone): what needs a decision first, each record with its scope, its writer (the crewmate and task) and its taint, and approve, retract, restore, edit (you become its author and the taint is cleared, so the app asks first for a record from untrusted content; the first author is kept) and delete (final: the text is gone from the server). Only owner connections can use the commands; a crewmate's own connection gets `crew.knowledge.forbidden`.

## MCP tools for the agent

Each crewmate's agent gets a stdio MCP server, `atlas-crew-mcp` (`atlas mcp --crewmate <id>`; `--bot` is a hidden alias), registered for the task. Environment: `ATLAS_HOOK_PORT`, `ATLAS_HOOK_TOKEN`, `ATLAS_CREWMATE_ID`, `ATLAS_PANE_KEY`.

A headless engine gets the same server, described once (`crew/engine/launch.rs`) and rendered per engine, for that run only and never into your repo: `claude` reads `<crewmate dir>/mcp-config.json` (`--mcp-config`); `codex exec` gets `-c mcp_servers.atlas.{command,args,env}` overrides plus `default_tools_approval_mode="approve"`, because `codex exec` has nobody to ask and would otherwise cancel every call of the server ("user cancelled MCP tool call", openai/codex#29857); `opencode run` gets the config inline in `OPENCODE_CONFIG_CONTENT`, in the `mcp.<name>` shape that opencode 1 and 2 both load (2 reads it natively, 1 cannot read 2's `mcp.servers`); `omp` has no flag for the servers of one run, so hostd starts it with `--extension <crewmate dir>/omp-atlas/`, a package whose `package.json` names the approval extension and whose `.mcp.json` is the server (`{"mcpServers": {"atlas": {"type": "stdio", ...}}}`); omp reads an extension package's MCP servers from that file, so an omp crewmate calls `capture`, `locate`, `ui_gate` and `ask_user` like the others. Every engine's process gets the `ATLAS_*` environment from one function, set after the crewmate's secrets, so a secret with one of those names (or `OPENCODE_CONFIG_CONTENT`) never replaces hostd's value.

| Tool | Use |
|---|---|
| `ask_user` | post a question to Desktop, Mobile or Telegram and block until answered (up to 30 min). Backed by `POST /crew/<id>/ask` |
| `set_profile` | change this crewmate's own name or role. Backed by `POST /crew/<id>/set_profile` |
| `set_ui` | mark this task as a [UI task](#ui-tasks-and-proof): it needs two captures the agent took to be done. Backed by `POST /crew/<id>/set_ui` |
| `capture` | screenshots of a URL in real browsers, attached to the task ([Captures](#captures)). Backed by `POST /crew/<id>/capture` |
| `locate` | which route file, component and selector draw a region of a screenshot ([Locate](#locate)). Backed by `POST /crew/<id>/locate` |
| `atlas_status`, `atlas_start_service`, `atlas_stop_service`, `atlas_logs`, `atlas_logs_search`, `atlas_wait_ready`, `atlas_url` | the project's own tools, scoped to the task's work tree; starting and stopping only for the services the repository's profile lists ([A crewmate's own dev environment](#a-crewmates-own-dev-environment-and-the-review-of-its-task)). Backed by `POST /crew/<id>/dev`; the tool runs in the MCP process, as the crewmate |
| `gate` | run the profile's gate through the heavy queue and record its exit code. Backed by `POST /crew/<id>/gate` |
| `gate_status` | how a gate run stands (`{run_id?, wait?}`): `running`, or `finished` with the exit code. Backed by `POST /crew/<id>/gate_status` |

| `ui_gate` | the fast UI gate: capture only what a change needs, rerun only failures, replay past bugs ([UI gate](#ui-gate)). Backed by `POST /crew/<id>/ui_gate` |
| `delegate`, `task_status`, `my_tasks` | hand work to another crewmate, read how it stands, list what was delegated ([Delegation](#delegation)). Backed by `POST /crew/<id>/delegate`, `task_status` and `my_tasks` |
| `knowledge_add`, `knowledge_search`, `knowledge_retract` | write, find and withdraw a record of the crew's [organization memory](#organization-memory). Backed by `POST /crew/<id>/knowledge_add`, `knowledge_search` and `knowledge_retract` |
| `approve` | answer a Claude permission prompt (`--permission-prompt-tool mcp__atlas__approve`) |

The hook routes live on the same local HTTP server as the agent hooks and need its token.

**What the engine loads.** `atlas setup` registers `atlas mcp` (the project tools, with no profile deciding what they start) in the user-level config of every agent, so on a crew server where the crew user ran it a headless engine could load it next to, or in place of, the server above. hostd therefore asks each engine for exactly one server. `claude` gets `--strict-mcp-config` (`--mcp-config` only: not `~/.claude.json`, a project `.mcp.json` or a plugin's servers, which also means a crewmate's claude has no MCP server of its own beyond this one), `omp` gets `--only-mcp atlas` (the server of its extension package; omp's own precedence decides when a user-level server is also named `atlas`) when its binary has the flag (omp 19.4.3 and later: hostd asks `omp --help` once per binary, remembered by path and modification time, as the crewmate's user when it has one), and `codex` and `opencode` get the server under the name `atlas`, which replaces an entry of that name in their config (`-c mcp_servers.atlas.*`, the inline `mcp.atlas`); a server of another name in their config still loads. A crewmate that runs as its own Linux user reads its own home, never the crew user's. **An omp older than 19.4.3** never fails a turn over the flag. A task you started runs without it, the audit says so once per binary (`engine_mcp_not_exclusive`: `engine`, `version`, `minimum`, `reason`) and the crewmate is listed with `engine_mcp_not_exclusive: true`, which Desktop and Mobile show as a warning under its permission mode. A task that is not yours (`Task::origin()`: a schedule, another crewmate, an outside event, a stranger's text) is refused before the turn, as [an engine that cannot ask](#permission-modes) is: it parks on the card the guards use (`refused`, so every client and Telegram show and answer it) that names the omp version found and says to update omp to 19.4.3 or later. **Retry** asks the binary again (a newer one is found by its modification time); **Override** runs the task anyway, your word, audited as `engine_mcp_overridden`; each refusal is audited as `engine_mcp_refused` (`task_id`, `engine`, `origin`, `version`). What is left: an agent in a terminal (no engine) reads the user's config as it always did, and a crewmate's own shell is the policy's to govern ([Policy](#policy)).

## One Linux user per crewmate

Issue [#200](https://github.com/codeatlasdev/atlas/issues/200). `atlas crew install` (re-run it on an existing server) sets up two socket-activated root services, both `atlas crew-spawn`, both reachable only by the crew user (socket mode 0660, group = crew user, and a `SO_PEERCRED` check):

| service | does | limits |
|---|---|---|
| `atlas-crew-spawn` | starts an engine binary (`claude`, `codex`, `omp`, `opencode`, by bare name, from a pinned directory) as `atlas-cm-<id>` (and, for the `gate` tool, `/usr/local/lib/atlas-crew/atlas run --heavy --label <label> -- sh -c <gate>`, only that line), hands hostd the pty or a socketpair, signals it, reports its exit and working directory, ends its leftovers; and runs **git as the crewmate** for hostd (one request, an allowlist of subcommands, see [git in the agent's tree](#one-linux-user-per-crewmate)) | `CAP_SETUID/SETGID/CHOWN/KILL/DAC_OVERRIDE`, read-only filesystem except `/var/lib/atlas-cm`; every request is validated (user shape, binary, cwd inside the crewmate's directory, no `LD_*`/`PATH`/`HOME` in env, signal list) |
| `atlas-crew-provision` | creates and removes a crewmate's user and directories, rewrites the egress rules | two operations, no free text (a user of the exact `atlas-cm-<12 hex>` shape); writes `/etc` and `/var/lib/atlas-cm` only |

hostd stays the unprivileged crew user under `NoNewPrivileges`. It asks the helper for each process and gets the pty master back over `SCM_RIGHTS`.

The helper's unit has no `NoNewPrivileges=` (on systemd 255 it takes the helper's own `CAP_SETUID` away) and no `MemoryDenyWriteExecute=`; what the first gave is set by the helper on every process it starts (`PR_SET_NO_NEW_PRIVS`, after the uid change). The second is a seccomp filter that every agent and every tool it runs would inherit, and Node's V8 aborts under it at start (npm, vite and tsc are Node; checked with Node 26 under `systemd-run -p MemoryDenyWriteExecute=yes`, while Bun and the native engines start), so only the provisioning service, which never runs an agent, has it. `ProtectProc=invisible` (systemd 247) hides other users' processes from every agent (the helper keeps `CAP_SYS_PTRACE` to see them for reaping and for a session's working directory), so one crewmate cannot read another's `/proc/<pid>/cmdline` or `environ`; `ProcSubset=pid` is not used because Node reads `/proc/meminfo`. Each crewmate gets its own `TMPDIR` (`<dir>/tmp`, `0700`) inside the helper's shared private `/tmp`, and a terminal is created close-on-exec from the start (`posix_openpt` + `TIOCGPTPEER`), so a fork on another thread cannot carry it into another crewmate's process. The listening socket systemd hands over (fd 3) is made close-on-exec: no agent and no git hook holds it.

Layout under `/var/lib/atlas-cm/<id>/`:

| path | owner | holds |
|---|---|---|
| `/var/lib/atlas-cm/<id>/` itself | root, 0711 | nothing of its own: the crewmate and hostd only walk through it, and nobody can rename or replace what is in it. It used to belong to the crewmate, which could swap `memory.md` or `work` for a link and have the root provisioning service change the owner or mode of the file behind it (`/etc/passwd`, another crewmate's directory); the service now refuses a link at any entry and changes owner and mode only through the opened file |
| `home/` | crewmate, 0700 | `$HOME`: the agents' sign-ins |
| `work/` | crewmate, group = the crew user's own group, 2770 (setgid) | the checkout (a full clone, since a worktree would point into the crew home); hostd writes it through that group (its groups are fixed when it starts, so a group made later for each crewmate could never be one of them) |
| `crew-runtime/` | crew user, group crewmate, 0750 | what the agent reads and cannot change: MCP config, omp approval extension, hook endpoint file, git config, hostd's mirror of the project (`<project>.git`) |
| `memory.md` | crewmate, crew group, 0660 | the agent appends, hostd edits it for the apps (both open it without following a link) |

Other behavior with isolation on:

- **Hook endpoint.** The hook server listens on one loopback port the firewall names (47631; random when taken, and isolated crewmates then cannot report). Each crewmate has its own token (`<crewmate dir>/hook-token`, in its environment and `crew-runtime/hook-endpoint.env`) that opens only its own routes: every agent-facing route of its own id (`ask`, `set_profile`, `capture`, `locate`, `ui_gate`, `set_ui`: the one list `AGENT_ROUTES` in `agents/hook_auth.rs`), and hook events for its own panes. Another crewmate's route is `403`, the webhook route is never open to an agent, a wrong token is `401`. The global token is unchanged and is not given to isolated agents. **A call is also the task that makes it** ([#951](https://github.com/codeatlasdev/atlas/issues/951)): the tasks of one crewmate share its user and token, so the pane key in a request (`crew:<id>:<task>`) is text the caller chooses. hostd asks the spawn helper which live task holds the loopback connection (the kernel's socket table, then the task whose agent the holding process descends from: the helper labels the agent it spawns with its task) and serves the request only if the pane names that task. A task that names a sibling's pane gets `403`, so does a process an ended task left behind (its agent is gone, so it descends from no live task), and so does a connection the helper cannot place or that two tasks hold; each refusal is audited (`hook_refused`, with the reason). `atlas crew status --json` has `hook_binding: {active, ptrace_scope}`. An agent runs its hook command or MCP server as a descendant of itself, whatever session it puts it in; omp's own MCP daemon would not be, so a task's omp runs with `mcp.shared: false` (`PI_CONFIG_FILES`, `crew-runtime/omp-overlay.yml`). A helper older than hostd (not restarted after an update: re-run `atlas crew install`) does not advertise `peer_task`; hostd then serves as before and audits `hook_binding_off` once per start. The binding holds as far as tasks of one user are kept apart, which they are not completely: with `kernel.yama.ptrace_scope = 0` a task can attach to a sibling's process and be it (`status` says so), and, whatever Yama says, a task that writes a file a sibling's task executes (the clone's shared `.git/config` such as `core.fsmonitor`, `.git/hooks/`, shell rc files or tool directories in the shared home) becomes that sibling for hostd. A per-task write sandbox ([#1004](https://github.com/codeatlasdev/atlas/issues/1004)) is what closes that; until then the binding stops a task forging a sibling's pane key and an ended task's leftovers, not a sibling that plants code. Two availability limits remain, never a bypass: tasks of one user can starve each other's hook calls (a task can hold its crewmate's few lookup places, or more than 65 536 open files, so that every lookup of that crewmate is refused; closed by #1004 or a per-task cgroup), and the TCP table the lookup reads is shared by every crewmate of the server, so one that opens a very large number of listening sockets on loopback gets the lookups of the crewmates beside it refused (each lookup is bounded to 100 000 rows and 250 ms) until it stops; the exact `sock_diag` lookup that removes it is [#1043](https://github.com/codeatlasdev/atlas/issues/1043). A task that is no longer `running` or waiting for an answer cannot call `capture`, `dev`, `gate`, `ui_gate`, `set_ui` or `git_credential`, on any server.
- **Egress.** One nftables chain per crewmate user (`meta skuid`): replies, DNS, the hook port on loopback, then a drop for the rest of loopback, `10/8`, `172.16/12`, `192.168/16`, `169.254/16` (cloud metadata), `100.64/10`, `fc00::/7`, `fe80::/10`, `64:ff9b::/96` and the local-use `64:ff9b:1::/48` (NAT64, RFC 8215: they carry any IPv4 address, private ones too, so on an IPv6-only network a crewmate cannot reach IPv4-only hosts), then TCP 22/80/443, then drop. The file is `/etc/atlas-crew/egress.nft`, replayed at boot by `atlas-crew-egress.service`, which is `PartOf=` and `After=nftables.service` so a restart of nftables (Debian's `/etc/nftables.conf` starts with `flush ruleset`) loads the table again with it, and `ReloadPropagatedFrom=nftables.service` with an `ExecReload` that loads it, so a `systemctl reload nftables` does too. While the `atlas_crew` table is missing the spawn helper starts nothing for a crewmate (an agent or a git request; it checks with `nft list table inet atlas_crew`, which is why its unit keeps `CAP_NET_ADMIN`; a crewmate process never has it) and the task fails naming the table. The policy is the same for every crewmate today (`Policy` supports per-user ports and extra destinations; there is no setting for it yet). Each chain also holds the crewmate's own [egress section](#egress-per-crewmate) (denied hosts and SSH are refused first), and lets it reach the capture proxy's ports on loopback (47640 to 47671; [Where the capture runs](#where-the-capture-runs)).
- **Engines** are installed system-wide with each vendor's own install line under `/usr/local/lib/atlas-crew/engine-home` and linked into `/usr/local/lib/atlas-crew/engines`, the first directory the helper searches. Updating an engine is the vendor's own update, run as root there.
- **Toolchains** are the operator's, installed once ([Toolchains for crewmates](#toolchains-for-crewmates)): the helper gives every crewmate process one read-only `RUSTUP_HOME`, a `CARGO_HOME` of its own and rustup's auto-install off. Node and bun need nothing like it: each is one binary that reaches crewmates through the helper's pinned directories (`engines/`, `/usr/local/bin`, `/usr/bin`; node from the distribution or nodesource, bun linked into `/usr/local/bin`), and neither fetches a second copy of itself for a project's pin (`bun install` caches in the crewmate's own `$HOME`).
- **Create and delete.** `crewmate_create` creates the user first and saves nothing if that fails (for example out of system uids: `useradd --system` has about 900). `crewmate_delete` ends its processes and removes the user and directory. A crewmate that exists without a user (imported, or made before the install) gets one when its first task starts.
- **Sign in** as the crewmate: `atlas crew login <server> <agent> --crewmate <id>` (over ssh as your admin user to the server, where the crew user's hostd opens the engine's sign-in terminal, the request the phone's sign-in sends; the spawn helper starts it as the crewmate under the same confinement as its agents: no `sudo -u` shell of the crewmate's own, so a hook or MCP server the crewmate planted in its home never runs outside the sandbox). Hook registration (`atlas setup <agent> --apply`) is also per user.
- **Sign in from the phone, per crewmate.** `crew_engine_login {engine, crewmate}` opens the engine's login terminal as that crewmate through the helper (in its own home), and `crew_engine_status {refresh?, crewmate}` runs the engine's status command as it. Without `crewmate` they are the crew user's, as before. On a server without the helper a `crewmate` is refused (never answered with the crew user's sign-in), and a task that fails with the engine's own auth error flips that crewmate's row, with `{"ev":"crew_engine_auth","engine","state","crewmate"}`.
- **One launcher.** A headless turn (`claude`, `codex`, `opencode`, `omp`, and the reply summarizer) is built once in `engine/launch.rs` (`TurnCtx::command`: work dir, crewmate secrets, then hostd's `ATLAS_*`, which win) and started by `launch::output` / `launch::rpc`, which run it as the crew user or, through the helper, as the crewmate. Cancel, pause and the 2 h timeout end the process tree either way: the helper's `signal` goes to the session's process group (every spawn is its own session), and it never uses `reap`, which ends every process of the crewmate, a terminal agent included.
- **git in the agent's tree runs as the crewmate, never as hostd.** The checkout and its `.git/config` belong to the crewmate, and git runs what that config names (`core.fsmonitor`, clean/smudge filters, `core.sshCommand`, credential helpers, `protocol.ext.allow`); `--no-ext-diff` and similar flags do not cover them. hostd (the crew user) owns `hostd.token` and reads every crewmate's secrets, so every git call it makes in a crewmate's tree (the guards' `diff`, `ls-files` and `log`, the gate's repo check, the branch for the GitHub reply, the fetch and the clean start before a task, the clone) is a `git` request to the spawn helper: `git` in a pinned directory, as the crewmate, subcommand from a fixed list (`clone fetch pull status rev-parse symbolic-ref remote diff ls-files log merge-base worktree rev-list for-each-ref branch checkout add commit`, never an option first; `for-each-ref` reads the [leftover branches](#a-clean-tree-for-every-task) and `branch` is only `branch -D` of one of that crewmate's own branches, `crew/<the crewmate's id>/leftover-<task id>` or a task's `atlas/<the crewmate's id>/task-<task id>/<base>` (ids made of letters, digits, `-` and `_`, the base's segments also with `.`, never `..` or a leading `-`; any other form of `branch`, another crewmate's branch or any other name is refused by the helper), and the last three start a task on a clean tree [above](#a-clean-tree-for-every-task), and a `commit` is authored `Atlas crew` whatever the crewmate has configured), in a directory of that crewmate, with a fixed environment, a deadline that ends its process group and a size limit on its output (`CrewStore::git_in`, `crew/gitrun.rs`, `spawn/git.rs`). The clone is made the same way, so the checkout is the crewmate's own (it can commit and edit every file). **The crew user's GitHub login (`gh auth token`) is never given to a process that runs as a crewmate**: the crewmate controls its checkout, its `~/.gitconfig` and `/proc/<its git>/environ`, and that token reaches every repository the operator's account can. A crewmate with a `GITHUB_TOKEN` secret of its own clones and fetches the real URL with that token (its own credential, its own reach). Any other gets a **mirror**: hostd makes and updates a bare mirror of the project (`refs/heads` and tags) at `crew-runtime/<project>.git` with the crew user's login, in its own process with a cleared environment, no hooks (`core.hooksPath=/dev/null`, `core.fsmonitor=`) and no global or system git configuration (`crew/mirror`), and the crewmate clones and fetches `file://<mirror>` with no token at all; its `origin` fetches from the mirror and pushes (`remote.origin.pushurl`) to the project's URL. `crew-runtime/` is the crew user's and `0750` with the crewmate's group, so the crewmate can read the mirror and change nothing in it, and a project is mirrored per crewmate: another crewmate cannot enter it. The mirror is refreshed before each task, so a crewmate without a token of its own sees GitHub as of the start of the task. When a `GITHUB_TOKEN` secret is set after the clone, the next task's fetch moves `origin` back to the project's URL and unsets the push URL (an `origin` that is not hostd's mirror is left alone). Its fetch runs in its own `work/` (never in a directory its own `git worktree list` names), and a git request, like an agent, runs with the crewmate's cgroup leaf, `no_new_privs`, only stdio open and its working directory entered **after** the uid change (`Command::current_dir` entered it as root and followed any link in it). hostd keeps no git config for the tree (`safe.directory` is gone with it), and puts the staged screenshots out of `git add -A` with a `.gitignore` inside `.atlas/attachments/` instead of editing `.git/info/exclude`. Deleting a crewmate removes its clone with its user, not through a shared clone's worktree list.
- **Fail closed.** If the server has isolation installed (the crewmates' directory or an `atlas-cm-*` user exists) and the spawn helper's socket is missing (a stopped socket unit, a helper that never started), hostd does not run crewmates as the crew user: every task fails with that reason and the command that fixes it. Only a machine with no trace of the install runs crewmates the old way.
- **Migration.** Existing crewmates get users during the install. Old checkouts are renamed `work.pre-isolation` (they were worktrees of a clone in the crew home that the crewmate's user cannot read; the next task clones again), `memory.md` moves on the first task (the old file is kept as `memory.md.pre-isolation`), and agents must be signed in again per crewmate (their shared sign-in stays with the crew user). Nothing is deleted.
- **A memory cap per agent** ([#296](https://github.com/codeatlasdev/atlas/issues/296)). The helper's unit delegates its cgroup (`Delegate=memory pids`, `DelegateSubgroup=helper`; the one cgroup path it may write is in `ReadWritePaths=`, `ProtectControlGroups=yes` stays) and keeps one leaf per crewmate, `cm-<id>`, with `memory.max` = the cap, `memory.oom.group=1` (the kernel kills the agent's whole process tree, never half of it), no swap and `pids.max=4096`. The agent joins its leaf before it changes user, so it never runs uncapped. One agent that goes past its cap dies alone: hostd, the other crewmates and the server stay up, where before only the whole service's `MemoryMax=80%` could stop it, taking everyone with it. The cap is `agent_memory_max` when set, otherwise 75 % of the server's memory divided by `max_agents`, never under 1 GiB (16 GiB and 4 agents: 3 GiB each). Changing `agent_memory_max` or `max_agents` rewrites `memory.max` of the leaves that exist, and hostd tells the helper the cap before each agent starts, so a helper restart never leaves agents on a stale one. When the kernel killed an agent, its task fails with **"ran out of memory (cap 3 GiB); raise agent_memory_max"** instead of a bare exit code (the helper compares the leaf's `memory.events` `oom_kill` count before and after the session). No cgroup v2, no delegation (systemd older than 236, or a unit the install did not rewrite), a Mac or a non-root helper means no cap, one line in the helper's journal and `memory_cap: {available: false, reason}`; agents still run. `atlas crew install` rewrites the units and `try-restart`s a running helper (agents survive: `KillMode=process`), so re-run it to get the cap on an existing server. Agents now live in the helper's cgroup, not under hostd's unit, so `MemoryMax=80%` of `atlas-crew.service` no longer counts them; the per-agent caps do.
- **The gate has a memory budget of its own** ([#992](https://github.com/codeatlasdev/atlas/issues/992)). A cargo workspace's `clippy` does not fit an agent's cap (1.5 GiB on an 8 GB server) and, run in the agent's leaf, the kernel killed the agent with it. The helper now starts a gate (and only the `gate` tool's `run --heavy` line) in `heavy/`, a node of its cgroup next to the crewmates' leaves: `memory.max` is the **heavy budget** for every gate together, no swap, and each job gets a leaf of its own below it (`<crewmate>-<n>`, `memory.oom.group=1`, removed when the job ends), so a job stays attributed to its crewmate. The user, the groups, `no_new_privs`, the working directory and the firewall chain do not change: the child still becomes the crewmate's user (the egress rules match its uid), only its cgroup is another. The heavy queue's slots already bound how many gates run at once. The budget is `heavy_memory_max` (`crew_settings_set`, bytes, at least 64 MiB, `0` back to the default) or what the server has left after 1 GiB for hostd and the system and 512 MiB for each of `max_agents` agents (an 8 GB server: about 4.75 GiB); `crew_settings_get.heavy_memory` reports it (`{bytes, source: "setting" | "computed", applied, reason?, mem_total}`), and so does `atlas crew status --json` (`.hostd.crew.heavy_memory`). A gate the kernel kills for memory ends as **the gate's failure**: the review and the `gate_run` audit line say `the gate ran out of memory (cap 4.8 GiB); raise heavy_memory_max`, the task stays `done` and the agent is not touched. A helper from before this change (`atlas crew status` says it is behind) has no heavy node and runs the gate in the agent's leaf, as it always did.
- **Export** follows the memory into the crewmate's directory. Agent sign-ins and checkouts were never exported.

Not covered: `ProtectProc=invisible` needs systemd 247 **and** Linux 5.8 (`hidepid=invisible`); on systemd older than 247 (Ubuntu 20.04, focal) or an older kernel it is ignored, so crewmates can read each other's `/proc/<pid>/cmdline` (the task prompt, the commands their tools run with variables expanded); a prompt still travels on the engine's command line; the GitHub login (`gh`) is still the crew user's and shared by every crewmate that has no token of its own (hostd uses it, in its own process, to fill the mirrors: a private project one crewmate has is reachable by whoever the operator's account reaches, only not by the crewmates); a crewmate's egress is the [egress section](#egress-per-crewmate) of its policy (host rules go by resolved address, so they follow a name with a delay of at most 5 minutes); the engines in `engine-home` are shared and root-installed. Also not covered (security review 4, known limits):

- **The hook port can be taken (S-A).** Port 47631 is above 1024 and hostd falls back to a random port when it is busy. A process a crewmate detached (cancelling a task kills the process group, never `reap`) can bind it while hostd restarts; every crewmate's hooks then stop (approvals included), and an agent that survived the restart with `ATLAS_HOOK_PORT=47631` would send its hook token and events to that process. The window is short (the engines usually die with their terminal). The fix is for systemd to hold the port (`ListenStream=127.0.0.1:47631`) and to end a crewmate's leftover processes when its task ends; neither is done.
- **Shared kernel namespaces.** `/proc/net/{tcp,unix}` and the other leaves' `cgroup.procs` and `memory.*` show another crewmate's pids, ports and socket names (no content). Abstract unix sockets have no permissions and are shared (one network namespace; nothing in Atlas listens on one), and so are SysV IPC and POSIX message queues. Files a crewmate writes to a literal `/tmp/x` are closed to other crewmates (`umask 007`), but `/tmp` itself and `/dev/shm` are the helper's, shared.
- **The prompt is on the command line**, visible to other logins of the host outside the helper (`ps`). `<crewmate dir>/tmp` (a crewmate's `TMPDIR`) is never cleaned.
- **hostd and a crewmate's tree (the class of reviews 4 and 5).** hostd runs as the crew user, which reaches every crewmate's tree, and an isolated crewmate controls its own (links, `.git/config`, `atlas.yaml`). So for an isolated crewmate hostd never runs anything with a cwd, config or script from that tree (git goes through the helper as the crewmate, `gitrun::Git`; an engine through `Request::Spawn`) and opens its files only with `spawn::layout`'s `*_beneath`/`*_nofollow` helpers, which refuse a link at any component. Consequences you can see: the UI gate reads only the `affected:` block of `atlas.yaml` (beneath the root) and **refuses `affected.command`** for such a crewmate (it would run as the crew user; pass `routes`, or declare `affected.rules`), lists the files of its cache key with `git ls-files` as the crewmate and keys nothing (it captures again) in a tree that is not a git checkout, and reads and writes `.atlas/ui-regressions.json` beneath the work tree (in place, not atomically); `locate` opens the image beneath the tree and no longer says whether a path outside it exists; a hook event of a crewmate cannot name a `session_file` for hostd to open. A grep guard (`crew/tests/structure.rs`) fails when code of the tree-facing files touches the file system or starts a program without a `// tree-access:` line saying why it is safe, when git is started outside `gitrun`, or when project config or the affected plugin is used outside the gate's `Tree`. Not covered: a project path an operator set (not a crewmate's tree), and a crewmate that does not run as its own user.
- **`capture`, `locate` and the UI gate run as the crew user.** For an isolated crewmate the browser is started behind a proxy that refuses private, link-local and metadata addresses and every port of this machine that is not listened on by that crewmate's own user (`/proc/net/tcp{,6}`), for every request and every hop of a redirect, connecting to the address it checked; a URL with a forbidden host is refused before any browser starts. Not covered: the server's own public address when it is NATed (an elastic IP is on no interface, so it reads as a remote host), a port a crewmate's server takes after the capture began, and UDP (the browsers' QUIC is off behind a proxy). Each engine first proves it sends loopback (`127.0.0.1`, `localhost`, `[::1]`, `127.0.0.2`) through the proxy and is not used if it does not (chromium does, checked; webkit has not been run through that check by the tests, which have no webkit).
- **More limits of the capture proxy (review 5).** The check and the connect are two steps: a crewmate that binds a port, lets a capture of it start, and a restart loop of another crewmate's server that takes the port in that window is served (S-2; hard to use: the other server must bind exactly then, and the guard would have to be asked about it). WebRTC sends UDP straight out under Chromium's default policy: it allows STUN/TURN probing and port scanning, not reading content. The server's public address through a hairpin NAT reaches another crewmate's `0.0.0.0` listener, but only on a port already open to the internet. Agents have `AF_NETLINK` and nothing restricts user namespaces, so the kernel's nf_tables code is reachable by them: that is kernel hardening (`kernel.unprivileged_userns_clone`, `user.max_user_namespaces=0`), not something Atlas can add. `[::]` and `0.0.0.0` are refused outright (a connect to them goes to loopback), and an IPv4 wildcard listener never stands for an IPv6 address.
- **Not covered (review 6, to fix next).**
  - **N4: the capture browser (fixed, #693).** Before, `runner.mjs` ran as the **crew user** with Chromium's sandbox off, so an exploited page reached every crewmate. It now runs as the crewmate ([Where the capture runs](#where-the-capture-runs)); Chromium's own sandbox is on when the kernel lets that user start one, and the report says when it was not. What an exploited page reaches is what the crewmate itself reaches. The pinned Chromium moves only when the operator re-runs `atlas crew browsers install`, so keep it current.
  - **L2: `capture` and `locate` are not under the crewmate's cgroup cap** (node and the browsers run as the crew user) and the number of concurrent calls is not limited.
  - **L3: an owner-confirmed trigger.** A `Service` trigger reads `<project_dir>/.logs/<service>.log` with a blocking open that follows links (a FIFO there hangs a worker; a link is a one-bit oracle), and a `File` trigger polls with `std::fs::metadata`. Both only after the owner confirmed the trigger card.
  - **L4: the PR guard reveals which issues exist in a private repo.** `infer_github_repo` reads `origin` from the crewmate's git config, and `invented_refs` checks `#N` with the operator's GitHub login, so a crewmate can learn which issue numbers exist in a private repository the operator can see.
  - **L5: the owner's own tools in a crewmate's tree.** `mobile/shell.rs` opens the crew user's login shell there, and the owner's general `git_status`, `git_diff`, file and language-server APIs take a `root`: pointed at an isolated crewmate's `work/`, they run git as the crew user, including that crewmate's `core.fsmonitor`. Prompt hooks and these calls are stopped by git's dubious-ownership check (no global `safe.directory` is set), and no client opens a crewmate's tree this way by itself; it is the owner's own action. Do not point them at a crewmate's tree.
  - **Other NAT64 and 6to4 prefixes.** An operator's own NAT64 prefix inside global address space and `2002::/16` (6to4) are not refused; on a network that uses them, add them to the egress file by hand.
  - **An operator-set `workdir` (or a path project) must not be writable by the crewmate.** `git_in` decides by path, so for these git runs as the crew user even in an isolated crewmate's tree, and hostd opens it with plain `std::fs`. Point it at a folder only the crew user writes.
- **The loopback drop also blocks an agent's own `localhost` servers**: tests that use supertest or a local database fail inside an isolated agent. Not a security problem; the cost of dropping loopback for the rest of the server.
- **`recv_with_fds`** in the helper still calls `recvmsg(…, 0)`; only hostd sends on that socket, so nothing can use it.

## Toolchains for crewmates

Issue [#990](https://github.com/codeatlasdev/atlas/issues/990). A repository that pins its Rust in `rust-toolchain.toml` (`channel`, `components`, `targets`) needs that exact toolchain for the gate. A crewmate that is its own Linux user cannot install it: rustup would download the pinned channel into the crewmate's home (about 1.7 GB each, and a channel without `rustfmt` or `clippy` still fails the gate). So the server has **one** shared Rust home and the crewmates only read it:

```text
/usr/local/lib/atlas-crew/rust/cargo/bin/   rustup and its proxies (cargo, rustc, cargo-fmt, cargo-clippy, rustfmt, ...)
/usr/local/lib/atlas-crew/rust/rustup/      toolchains/<channel>-<host>/ with their components and targets
```

- **Owned by the crew user, world-readable, writable by nobody else.** Crewmates are other users in no shared group, so the folder is `a+rX,go-w`: they run the toolchain and cannot change it or add to it.
- **What every crewmate process gets** from the spawn helper, after the variables the request carries (so a secret named `RUSTUP_HOME` cannot override them): `RUSTUP_HOME=/usr/local/lib/atlas-crew/rust/rustup`, `CARGO_HOME=<crewmate home>/.cargo` (the registry and what it builds are its own to write, and stay in its home), and `RUSTUP_AUTO_INSTALL=0`, so a toolchain nobody installed fails at once with rustup's own message instead of a 1.7 GB download (rustup 1.28 and later; the variable is documented in the rustup book). The proxies directory comes after the engines and before `/usr/local/bin` on the helper's `PATH`, so a `cargo` linked into `/usr/local/bin` by hand cannot shadow the pinned one.
- **You install what a repository pins with one command**, from any computer that can ssh to the server: `atlas crew toolchain sync <ssh-target> <project folder>` reads the project's `rust-toolchain.toml`, adds only what the home lacks (the first channel installed becomes rustup's default), makes the home read-only for crewmates and tells hostd, which writes the audit line `toolchain_synced` (`channel`, `components`, `targets`, `origin`). rustup itself is fetched once (pinned version, https only, sha256 checked before it runs); root only creates the folder. `--dry-run` shows the plan, `--json` is for scripts, `atlas crew toolchain status` reads the home back. It is safe to run again.
- **A task that needs what is missing does not start.** See [Project profiles](#project-profiles): the task parks with `toolchain_missing` and the command above, before any gate or agent spends time.
- **Clients.** `crew_toolchain_status` (read-only, so a phone shows it too) returns the toolchains of the home and, for each pin of the crew's projects, what is missing and the fix; Atlas Desktop shows it in the server's settings and runs the sync with the same sudo password flow as the capture browsers. Installing is the owner's, from a computer; `crew_toolchain_record` is refused on a phone.
- **System packages are yours.** A repository's build can need libraries no toolchain brings (Atlas Desktop needs GTK and WebKitGTK: without them the gate stops at `glib-sys`). Atlas does not install them: look at what the repository's own docs list and install it with your package manager as root on the server. For `codeatlasdev/atlas` that is the Linux list of [contributing.md](contributing.md#linux) (`libwebkit2gtk-4.1-dev build-essential libxdo-dev libasound2-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev` on Debian and Ubuntu).
- **Servers that linked rustup by hand** into `/usr/local/bin` can remove those links once `sync` ran: the shared proxies win on the helper's `PATH` either way.


## Captures

The `capture` tool lets a crewmate look at a UI instead of guessing: it opens a URL in **Playwright's chromium and webkit**, at several widths and in light and dark, and hands back one PNG per combination. A capture that returns is complete: if any requested combination is missing or failed, the tool returns an error that names each one (`webkit/390px/dark`), never a partial set.

```json
{"url": "http://localhost:5173/settings", "widths": [390, 1440], "themes": ["light", "dark"], "engines": ["chromium", "webkit"], "slow_network": false, "full_page": true, "steps": [{"do": "click", "selector": "#menu"}]}
```

Only `url` is required. Each field and what it means:

| Field | Default | Meaning |
|---|---|---|
| `url` | | `http://` or `https://` only. `localhost` and LAN addresses are allowed on purpose (the page is usually a dev server on the crew server), except for a crewmate that runs as its own Linux user: it may load only a server **its own user** listens on (its dev server on `localhost`), never another crewmate's, a private or link-local network, or the cloud metadata address (see "Not covered" above); `file:`, `data:`, `javascript:` and the like are refused |
| `widths` | `[390, 1440]` | viewport widths in px, 200 to 4000: a phone and a desktop |
| `themes` | `["light", "dark"]` | the page's `prefers-color-scheme` |
| `engines` | `["chromium", "webkit"]` | chromium is Chrome/Edge/Android; webkit is Safari, iOS and Tauri's WKWebView, where most "works on my machine" layout bugs live |
| `slow_network` | `false` | every request is delayed 400 ms, on every engine |
| `full_page` | `true` | scroll to the end (so lazy content loads), then shoot the whole page; `false` shoots the first screen |
| `steps` | none | at most 20 things to do before the shot: `click`, `fill`, `press`, `wait_for`, `wait_ms`. Selectors and text only, no script |
| `dom` | `false` | also write the page's element boxes next to each PNG (`<engine>-<width>px-<theme>.dom.json`): per visible element its tag, role, accessible name, visible text (clipped to 120 characters), `data-testid` and other `data-*` attributes, a stable CSS selector (`[data-testid=…]`, then `#id`, then a short `tag:nth-of-type` chain) and `x`, `y`, `w`, `h` in CSS px of the whole page at that width. A cell without its file is a failed cell. The files are kept next to the PNGs and each shot in the answer lists its `dom` (file name) and `dom_path`. This is what [`locate`](#locate) reads |
| `checks` | `false` | also run the [UI detectors](#ui-detectors-temporary) in each page after it loads and write their findings next to each PNG (`<engine>-<width>px-<theme>.findings.json`, a JSON list of `{detector, severity, message, rect?, selector?}`; `[]` is clean). Each shot in the answer then lists `findings` inline plus `findings_file` and `findings_path`. A cell without its file is a failed cell. The [UI gate](#ui-gate) always asks for it |

A call may ask for at most **16 combinations** (engines × widths × themes; repeats count once): split bigger matrices into several calls. The runner is stopped after 5 minutes. The default is 8 shots (2 engines × 2 widths × 2 themes).

**Where the shots go.** They are attached to the task as the agent's images (`source: "agent"`, through `crew::attachments`, so they are stored under `attachments/<task id>/`, fetched with `crewmate_attachment` and shown in the chat like any other image), and the tool's answer lists every combination visited with its file name. They are the proof a [UI task](#ui-tasks-and-proof) needs.

**Requirements** on the crew server, for this feature only:

- **Node.js 20 or newer** with npm (`node`, `npm`, `npx` on `PATH`), the floor of the pinned Playwright. `apt install nodejs` on Ubuntu 24.04 is Node 18 and is refused: use Node from [nodesource](https://github.com/nodesource/distributions) or another source. `atlas crew browsers status` says it plainly (`Node 18.19.1 found, need >= 20`). Nothing else in Atlas Crew needs Node.
- `atlas crew browsers install <ssh-target>` (or `atlas crew install <ssh-target> --browsers`), once, on Debian or Ubuntu. **No npm code runs as root.** In order:
  0. as root, one `install -d`: `/usr/local/lib/atlas-crew/capture/`, owned by the crew user and readable by everyone (the runner runs [as the crewmate](#where-the-capture-runs), which cannot enter the crew home). A runtime a server has in `<crew home>/.atlas/capture/` from before is copied there, then removed;
  1. as the crew user, `package.json`, a `package-lock.json` embedded in atlas (`crates/atlas-host/src/crew/capture/package-lock.json`), `runner.mjs` and `detectors.mjs` (the runner imports it) are written to `/usr/local/lib/atlas-crew/capture/`;
  2. as the crew user, `npm ci`: it installs exactly the locked `playwright` and `playwright-core` (one version, `PLAYWRIGHT_VERSION` in `crates/atlas-host/src/crew/capture/mod.rs`) and checks every tarball against the integrity hash in the lock, so a registry that serves something else fails the install instead of running;
  3. as the crew user, `npx --no-install playwright install chromium webkit` downloads the browsers into `/usr/local/lib/atlas-crew/capture/browsers/`, readable by every user on the server;
  4. as the crew user, `npx --no-install playwright install-deps --dry-run chromium webkit` only *reports* which system libraries are missing (`Missing system dependencies (N):` and one package name per line);
  5. atlas reads that report and accepts only package names matching `^[a-z0-9][a-z0-9.+-]*$` (so no space, quote, `;`, `&`, `|`, `$`, backtick or leading `-`), a count that equals the list, and nothing else: any other line is an error shown to you and nothing runs as root. **Atlas builds the one root command itself**, `sudo apt-get update && sudo apt-get install -y --no-install-recommends <those names>`: nothing npm prints is ever executed as a command.
  Re-run it to repair, or after an `atlas crew update` that moves the pin.
- About 1 GB of disk for the two browsers and a few hundred MB of RAM per capture.

`atlas crew browsers status <ssh-target>` prints one line per missing piece, and a crewmate that calls `capture` on a server without the browsers gets the same instruction as the tool's error.

### Where the capture runs

On a server where crewmates are their own Linux users, `capture`, `locate` and `ui_gate` run `node runner.mjs` **as the crewmate**, through the spawn helper, not as the crew user ([#693](https://github.com/codeatlasdev/atlas/issues/693)). So an exploited page is the crewmate's own process: in its memory cgroup, behind its egress chain, with no way to read another crewmate's `secrets.json`, sign-ins or tree, or hostd's files (`atlas-crew` home is 0700). In detail:

- The helper starts `node <runtime>/runner.mjs` and nothing else but an engine: `node` is accepted only with exactly that script, from `/usr/local/lib/atlas-crew/capture/`, which the crewmate cannot change.
- The runner reads its spec on stdin and prints the report as the last line of its output (the helper merges stderr into it, and Playwright warns there). Its files go to `<work>/.atlas/capture/<run>/` of the crewmate, the one place hostd and the crewmate both reach. The crewmate controls that tree, so hostd reads each file the report names **beneath** that folder without following a link, copies it into its own scratch folder and removes the run's folder; a path outside the folder, a name that climbs out of it and a link are refused.
- **The proxy.** The page is still loaded only through the [capture proxy](#one-linux-user-per-crewmate), now listening on one of loopback ports 47640 to 47671, which every crewmate's chain lets through (the chain drops the rest of loopback). **hostd binds and holds all 32 ports for as long as it runs** and lends one to each capture, so no crewmate can bind one (to talk to another crewmate through the chains' exception, or to take them all and stop every capture). The proxy serves only connections made by a socket of the crewmate it was started for (the kernel's `/proc/net/tcp` says whose), so another crewmate that connects to a port gets `403`. The uid is checked in the accept loop, before the connection takes a slot: another user's connection gets one short `403` and is closed with a reset (so no `TIME_WAIT` socket stays on hostd's side), so a flood from it cannot take the slots of the crewmate's own capture. A connection is held to a 10-second request head, 64 at once per capture and 5 minutes for a tunnel, every one ends with the capture, and a tunnel's destination is judged again every 2 seconds by the rules as they are then, so tightening a crewmate's `egress` ends its open tunnels within seconds. The destinations of a denied name are also looked up when the request arrives (kept 5 seconds), so an alias of a denied host is refused even when the recorded addresses are stale (a round-robin or geographic DNS name can still give hostd and the alias different addresses: the same limit the firewall chain has). The ports sit inside Linux's ephemeral range, so `atlas crew install` writes `/etc/sysctl.d/60-atlas-crew-ports.conf` and applies it at once: the value is what the kernel reserves now plus `47640-47671` (deduplicated, ranges merged), so ports a server reserves for other software stay reserved and a second install changes nothing; the kernel never hands one of ours out to a connection. `atlas crew uninstall` gives back only that range and removes the file. Software that installs its own `ip_local_reserved_ports` in a file that sorts after ours can still replace the value at the next boot: keep the proxy's range in it. Every crewmate's firewall chain starts by dropping TCP sent from those ports (hostd owns every legitimate listener there, and a crewmate that bound one without listening would otherwise be a channel to the others). The hostd unit gets `LimitNOFILE=65536`. A port that is already held when hostd starts (a process of a crewmate outlived the last hostd) is looked up in `/proc/net/tcp`, in any socket state, for its owner's uid **only**: if that is a crewmate user (`atlas-cm-<12 hex>`), hostd has the spawn helper end that user's processes, the way stopping the crewmate does, and binds the port; it never signals a pid it read from a port table. If anyone else holds it (root, hostd's own user, an unknown uid), nothing is touched, the audit says `capture_port_taken {port, uid}` once, and that port is not used until it is gone; the other ports serve the captures. If nobody can be found (a socket that is bound and never listens is not in the table), the bind is tried again on the next captures, 1 s, 2 s ... at most 30 s apart, so a stray socket costs a port only while it exists (the egress tick, every 30 s, tries them too). What is left open: between hostd stopping and starting again no one holds the ports (the provisioning service does not pass descriptors to hostd, `atlas_core::ipc` has no descriptor passing), and the reserved range is what keeps the kernel from filling that gap.
- **The proxy applies the crewmate's egress rules.** It connects from hostd's uid, which no chain binds, so it judges every public destination by what was applied to the crewmate's chain (the [egress section](#egress-per-crewmate)): a denied host, TCP 22 with `ssh` denied (a `CONNECT host:22` is an ssh connection) and any port the policy did not open are refused with the reason, for the page's own requests and for anything else that talks to the proxy (`curl -x 127.0.0.1:<port>` during a capture). With no applied set recorded for the crewmate (`<crewmate dir>/egress-applied.json`, written at every apply) the capture is refused: it fails closed. The same check runs on the URL before any browser starts.
- **The canary.** The runner starts each engine and loads a page of a server of its own on `127.0.0.1`, `localhost`, `[::1]` and `127.0.0.2`. Run as the crew user (no chain) the proxy refuses it, so a request that arrives proves a bypass. Run as the crewmate it is the crewmate's own server: the proxy serves it, the chain drops a direct connection, so a request that arrives proves the browser used the proxy, and none means it did not.
- **A limit.** One crewmate runs at most **2 captures at once** (`capture::limit::PER_CREWMATE`, `capture`, `locate` and `ui_gate` together); a third waits for one of them to end instead of failing. The runner is stopped after 300 s, with its process tree.
- **Chromium's sandbox** is on again: the runner launches Chromium with `chromiumSandbox: true` as the crewmate, and falls back to `--no-sandbox` only when that launch fails for want of a sandbox (user namespaces off, or restricted: Ubuntu 24.04's `kernel.apparmor_restrict_unprivileged_userns=1` makes an unprofiled Chromium fail this way, and `sysctl kernel.apparmor_restrict_unprivileged_userns=0` or an AppArmor profile for Playwright's Chromium turns it on again). The report says which one it got (`sandbox: {chromium: true|false}`, in the tool's result), and a fallback is audited as `capture_sandbox {chromium_sandbox: false, reason, required}`. Without the sandbox the page is still only the crewmate's own process, which is what the isolation protects; WebKit has its own.
  - **`capture_sandbox: required`** in the crew's policy file (`crew_policy_set {scope: "crew", rules, capture_sandbox: "required"}`; `preferred`, the default, is the behaviour above; an unreadable crew file counts as `required`) turns the fallback into an error: the runner is told not to fall back and a report that says it did is refused, naming the sysctl and the profile below.
  - **No AppArmor profile is shipped.** On Ubuntu 24.04 an AppArmor profile that grants `userns` to Playwright's Chromium is the narrow fix, but a profile loaded as root with `apparmor_parser` cannot be tested outside such a server and a wrong one is a security change of its own, and `atlas crew browsers install` runs nothing as root but `apt-get` and `install -d`. The operator can add one: `profile atlas-crew-chromium /usr/local/lib/atlas-crew/capture/browsers/**/{chrome,chrome-headless-shell,headless_shell} flags=(unconfined) { userns, }` in `/etc/apparmor.d/atlas-crew-chromium` (`abi <abi/4.0>,` first), then `apparmor_parser -r` it; or set `kernel.apparmor_restrict_unprivileged_userns=0`.
- Without the helper (a developer's machine) nothing changes: the runner runs as the user of hostd, from `<hostd dir>/capture/`.

## Locate

"Make this button bigger" arrives with a screenshot, not a file name. The `locate` tool turns a region of a screenshot into the files to edit: it reads the **live page** (the element boxes come from the same Playwright runner as [Captures](#captures), with `dom: true`) and the **work tree**, never the pixels, so there is no OCR and no guessing from the picture.

```json
{"image": ".atlas/attachments/task9/shot.png", "rect": [235, 615, 170, 58], "url": "http://localhost:5173/pricing", "width": 1440}
```

| Field | Meaning |
|---|---|
| `image` | required. Path of the screenshot **inside the crewmate's work tree**, where image attachments are staged (`.atlas/attachments/<task>/<name>`). A path that resolves outside the work tree (`..`, an absolute path elsewhere, a symlink out) is refused |
| `url` | required. The `http(s)` page the image shows (a dev server on the crew server works). The boxes cannot come from a picture, so without it the tool says so |
| `rect` | `[x, y, w, h]` in the **image's** pixels. Omit it to ask "what is this page": the page's main landmark comes first |
| `width` | viewport width to open the page at. Default: the image's own width when it is 390 or 1440 (the two widths `capture` defaults to), else 1440. A `rect` of an image of another width (a retina shot) is scaled onto the page |

**What it does**, in order: opens `url` in chromium at `width` (light theme, whole page) with `dom: true`; keeps the elements whose box **intersects** `rect` (the whole page without one); ranks them; maps the URL path and each candidate to source files; answers.

**Ranking.** For a `rect`, an element scores the geometric mean of the share of the element the region covers and the share of the region the element fills, so a button the region is drawn around beats the page-wide container that merely contains it. That is multiplied by a *specificity* (`data-testid` 1.0, role plus accessible name 0.7, visible text 0.4, nothing 0.1) and nudged up to 20% by depth (a deeper element is a narrower answer). Without a `rect` the `<main>` / `role=main` landmark leads, then the biggest named elements.

**Route files** are found by matching the URL's segments against the path of each file in the work tree (monorepo prefixes like `apps/web/` work; `node_modules`, `target`, `build`, dot folders and symlinks are not read):

| Framework | Files | Notes |
|---|---|---|
| SvelteKit | `src/routes/**/+page.svelte` | `[id]` is one segment, `[...rest]` one or more, `[[lang]]` optional, `(group)` folders are not in the URL |
| Next app router | `app/**/page.tsx` (also `.jsx`, `.ts`, `.js`, `.mdx`, and under `src/`) | same segment rules, `@slot` folders are not in the URL |
| Next pages router | `pages/**` (`index` is its folder; `_app` and `pages/api/**` are not pages) | |
| Flutter | `GoRoute(path: '/computers/:id')` in `.dart` files | `:id` is a parameter; a relative nested path (`settings`) matches the tail of the URL. Reported as `file:line` |

A static segment beats a parameter that also matches (`/settings` over `/[tab]`). The **component file** is the first file other than the route that contains the candidate's `data-testid`, else its visible text (3 characters or more); when only the route file has it, that is the answer.

**Answer.**

```json
{"url": "…", "width": 1440, "image_width": 1440, "ambiguous": false,
 "candidates": [{"route_file": "src/routes/pricing/+page.svelte", "component_file": "src/lib/PlanCard.svelte",
                 "selector": "[data-testid=\"buy-button\"]", "testid": "buy-button", "text": "Buy now", "score": 0.912}]}
```

At most 5 candidates, best first. **`ambiguous: true` when the top two scores are within 10% of each other**, and the answer then carries a `next` line; the tool's description tells the agent to `ask_user` with the candidates (selector and text) as the options and only then edit, never to pick one. A `rect` that touches no element, a `url` that fails to load and an image outside the work tree are errors the agent reads.

It needs the capture browsers ([Requirements](#captures)) and only works for a crewmate's own task pane, since it reads that crewmate's files.

## UI gate

`capture` looks at one page. The `ui_gate` tool decides **which** pages a change needs, remembers what failed, and never lets a fixed UI bug come back unnoticed. It uses `capture` underneath, so it needs the same browsers ([Captures](#captures)).

A **scenario** is one URL in a matrix of engine x width x theme (default chromium + webkit, 390 + 1440 px, light + dark). It has a stable id (12 hex digits of the URL and its sorted cells).

| Call | What it does |
|---|---|
| `ui_gate {action: "run", base_url}` | plans, captures, answers pass/fail per scenario with the capture names. `base_url` is where the app is served (`http://localhost:5173`); routes are joined to it. Optional: `routes` (pages to check instead of the ones the diff implies), `files` (changed files instead of the git diff), `force` (ignore the cache) |
| `ui_gate {action: "rerun_failed"}` | captures only the scenarios that failed last time on this task. Passed ones keep their verdict and are not touched |
| `ui_gate {action: "add_regression", url, note?, widths?, themes?, engines?}` | registers a UI bug the crewmate just fixed |

**The plan.** The changed files are the worktree's diff (`atlas_core::affected::changed_files`: committed since the merge base with `origin/main`, plus staged, unstaged and untracked). The routes they touch come from the same graph as the MCP tool `atlas_affected`: the `affected:` block of `atlas.yaml` (a plugin `command`, or `rules` with `routes:`), else nothing. For a crewmate that runs as its own Linux user only `rules` are used: the plugin `command` is refused (see "Not covered" in the isolation section). Each route becomes a default-matrix scenario. **Every regression is always added**, whatever the diff touches. A route that is not a page path (a wildcard, `GET /api`) is an error naming it, not a skipped page. A change that touches no route and a project with no regressions plans nothing and passes.

```yaml
affected:
  rules:
    - match: ['src/routes/docs/**']
      routes: ['/docs']
```

**Results per task.** Each scenario's verdict (pass/fail, capture names, the problems found) is saved in `<crewmate dir>/ui-gate/<task id>/ui-gate.json` after every scenario, so a restart, or a killed run, still knows what failed. The shots are kept next to it as `<scenario id>-<engine>-<width>-<theme>.png`.

**Cache.** A scenario's verdict is stored in the [task cache](cli.md) (`~/.atlas/cache`, shared with every worktree and `atlas run --cache`), keyed by the scenario id, the registered checks and the bytes of every project file git does not ignore, uncommitted edits included. A scenario that already passed over the same bytes is a **hit**: the runner is not started and the answer says `"source": "cached"`. Only passes are stored, so a failing scenario is always captured again; a hit whose screenshots are no longer in the task's folder is a miss. The cache cannot see the running app's data: pass `force: true` when the data behind a page changed.

**Regression registry.** `.atlas/ui-regressions.json` in the project:

```json
{ "regressions": [ { "url": "http://localhost:5173/pricing", "widths": [390], "themes": ["dark"], "note": "toggle clipped at 390" } ] }
```

`add_regression` writes it (the same scenario again only updates its note). **The crewmate commits the file with its fix**, which is how every other worktree and crewmate replays the bug. A file that is not valid JSON, has an unknown field or an entry `capture` would refuse is an error naming the file and what is wrong; the gate never treats an unreadable registry as an empty one, and `add_regression` never overwrites a file it could not read. Regressions are stored with their URL as written, so keep `base_url` stable across runs (a dev server on another port is another scenario).

**Passing.** A scenario passes when every requested combination captured without error and no registered check found a problem. Checks are the extension point: implement `crew::uigate::Check` (`fn name`, `fn run(combo, png) -> Result<Vec<Finding>, String>`) and register it in `uigate::check::registered()`. One is registered, `ui-detectors`: the [UI detectors](#ui-detectors-temporary) run in each page during the capture and a finding of severity `error` fails the scenario, reported per cell as `webkit/390px/dark: empty-band: 554 px of the page … hold no content`, with the element's selector when there is one; a `warn` is kept in the findings file and does not fail it. A check that cannot run fails the scenario (a gate that cannot look must not pass: a cell with no findings file, or one that is not a list of findings, is exactly that), and the registered check names are part of the cache key, so adding a detector re-captures what passed without it.

## UI detectors (temporary)

> **Temporary.** The detectors belong to `@codeatlasdev/ui` ([codeatlasdev/ui#1290](https://github.com/codeatlasdev/ui/issues/1290), requested by [#215](https://github.com/codeatlasdev/atlas/issues/215)): Atlas and every app of the kit must share the same rules. That package has not shipped, so `crates/atlas-host/src/crew/capture/detectors.mjs` is a local implementation of its API, written to be deleted. It has the same names and the same `Finding`, and it depends on no component kit (Atlas runs on customers' apps).

```ts
type Finding = { detector: string; severity: "error" | "warn"; message: string; rect?: DOMRectInit; selector?: string };
detect(page: Page, opts?: { only?: string[] /* + any threshold below */ }): Promise<Finding[]>
```

`capture {checks: true}` and the UI gate run it once per cell, after the screenshot, and write `<cell>.findings.json`. The detectors, with the heuristic each one uses (they favour a missed finding over a false one: a gate that cries wolf is switched off):

| Detector | Fails (`error`) when | Knobs (default) |
|---|---|---|
| `empty-band` | a stretch of the page's height holds no content: text, media, form controls and painted leaf boxes count, a bare wrapper or a painted box that spans a third of the page does not, fixed bars are ignored. A page that simply ends short of the screen is not a band | `emptyBandPx` (490 at ≤ 500 px wide), `emptyBandScreens` (0.6 of the viewport height on wider screens) |
| `gutter` | on a viewport ≤ `mobileMaxWidth` wide, text (measured on its own line boxes), controls or media sit closer than `gutterPx` to the left or right edge. A full-bleed image or video may touch it; off-screen things (a carousel, a drawer) are ignored | `gutterPx` (12), `mobileMaxWidth` (500) |
| `sibling-overlap` | two in-flow element children of one parent share at least `overlapMinPx2` px² and `overlapMinShare` of the smaller box. `absolute`, `fixed`, `sticky`, floats, dialogs, tooltips, menus, listboxes and popovers are overlays and are skipped | `overlapMinPx2` (16), `overlapMinShare` (0.15) |
| `raw-text` | a heading, button, `role=button\|tab\|menuitem`, label, table header, legend or summary is only an identifier: `snake_case`, `kebab-case` of two or more words, a UUID or a 16+ digit hex id. A sentence, a single word or anything with a space is not | none |
| `action-hierarchy` | one group has more than one visible, enabled **primary** action. Primary means `data-variant`, `data-kind`, `data-intent`, `data-emphasis` or `data-priority` equal to `primary`; or a class token `primary`, `cta` or ending in `-primary`/`_primary`/`-cta`; or a `type=submit` button with none of those attributes. A group is the nearest `form`, `[role=group\|toolbar\|dialog]`, `dialog`, `.actions`, `.button-group`, `.btn-group`, `footer`, `nav`, `section`, `article` or `header`, else the parent | none |
| `cls` | the layout shifts without recent input add up to `clsError`; from `clsWarn` it is a `warn`. The finding names the element that moved (`selector`) and where it is (`rect`). Chromium reports shifts itself; WebKit does not, so the runner measures the same quantity by hand (impact fraction × distance fraction of the outermost box that moved, per frame) from before the page loads. Both engines agree on the fixture | `clsError` (0.1), `clsWarn` (0.02) |
| `focus-after-tap` | after focusing a control that does something (button, `a[href="#…"]`, summary, `[tabindex]`, `role=button\|tab\|menuitem`) and activating it with Enter, the focus is on the page body. Focus moving into what it opened, or the control being removed, is fine. Links that would navigate away and submit buttons are not activated. The key press, not a pointer press, is deliberate: WebKit and Safari blur the active element on a pointer press and never focus a button, which is the engine's doing and not the page's | `tapMax` (6 controls) |

**Fixtures** (`crates/atlas-host/src/crew/capture/fixtures/`): `<detector>.fail.html` and `<detector>.fixed.html` for each, plus `clean.fixed.html`, an ordinary page (navigation, hero, cards, a form with its own primary) that must stay clean at 390 and 1440 px. `cargo test -p atlas-host crew::capture` runs every one of them in real chromium and webkit (it skips, printing why, on a machine without node or the browsers): the failing page must give an `error` from its own detector and only that one, the fixed page nothing. `empty-band.fail.html` is the 490 px band of #215.

**Removal plan**, when ui#1290 ships:

1. add `@codeatlasdev/ui` to `package.json`/`package-lock.json` of the capture dir (`PLAYWRIGHT_VERSION`'s neighbour in `capture/mod.rs`), pinned like Playwright;
2. in `runner.mjs`, replace `import { detect, observeShifts } from "./detectors.mjs"` with the package's import (the API is the same: `detect(page, opts)` and the init script that records shifts); the findings file, the Rust side (`capture/detectors.rs`, `uigate/check.rs`) and the tests do not change;
3. delete `detectors.mjs`, `DETECTORS_MJS` (`capture/mod.rs`), its line in `atlas crew browsers install` and `status` (`atlas-cli/src/commands/crew/browsers.rs`), and this section's "temporary" framing;
4. keep `fixtures/` and the real test as the acceptance of the package in Atlas (move them upstream if ui#1290 wants them).

Until then, a threshold that needs to change is changed in `detectors.mjs` and reported on ui#1290 so the package gets the same one.

## Security model

- **Dedicated user.** The crew user (`atlas-crew`, or the reused `atlas-bot`) has no sudo; it writes only its home and what agents create in `workdir`.
- **Systemd hardening.** `NoNewPrivileges=true`, `ProtectSystem=strict`, `ProtectHome=read-only` with `ReadWritePaths=<crew home>`, `PrivateTmp=true`, `ProtectKernelTunables=true`, `ProtectControlGroups=true`, `RestrictSUIDSGID=true`, `MemoryMax=80%`, `TasksMax=4096` ([the unit](#the-systemd-unit)). With the helper installed each crewmate has its own user ([below](#one-linux-user-per-crewmate)); without it they still share the crew user.
- **One Linux user per crewmate** ([details](#one-linux-user-per-crewmate)). Each crewmate runs as `atlas-cm-<id>`: the others cannot read its `secrets.json`, sign-ins or checkout, and an egress policy limits where it connects. Active only on a server where `atlas crew install` set up the helper; otherwise every crewmate shares the crew user as before.
- **Scoped SSH key.** `atlas crew install` appends your key to the crew user's `authorized_keys` only, never to the admin user's.
- **sudo once.** Install and uninstall need sudo; the running service never does. The sudo password, when Desktop passes it, comes over stdin and is dropped after the credential cache is primed.
- **No npm code as root.** `atlas crew browsers install` runs `npm ci` (from a lock embedded in atlas, integrity-checked), the browser download and Playwright's dependency report as the crew user. Only one command runs as root: `apt-get install -y --no-install-recommends <names>` that atlas builds itself from package names that matched `^[a-z0-9][a-z0-9.+-]*$` in the report; anything else in the report is an error and nothing runs as root. See [Captures](#captures).
- **Secrets.** Per-crewmate secrets live in `<crewmate dir>/secrets.json` (mode 0600), are injected as environment into that crewmate's agent only and are never returned in any reply. Terminals and secrets are never relayed to a phone.
- **Audit.** Every crewmate has an append-only log, written by hostd and never by the agent: each tool call the agent reports (full tool name and input, not the 80-character step), each approval asked and how it ended (`allow`, `deny` or `timeout`, and who answered: `desktop`, `phone:<node id>`, `telegram:<chat id>` or `none`), the task lifecycle, and changes to its approval mode, triggers, project, engine and secrets (a secret's name, never its value). See [Audit](#audit). Every line is hash-chained (`prev_hash`), the heads are signed and pinned by the desktop and the phone, and an incident review gets a signed export: see [Tamper evidence](#tamper-evidence).
- **Voice stays on your machines.** [Dictation](#dictation) recognises speech with a pinned, hash-checked whisper.cpp built on the crew server; the audio is deleted when the text is made (and after 10 minutes if an upload is abandoned), the key of an optional hosted engine never leaves the crew's secrets, and a failed engine is never retried on another one.
- **No CodeAtlas servers.** The only optional outbound call is the push relay (kind only). Details: [PRIVACY.md](https://github.com/codeatlasdev/atlas/blob/main/PRIVACY.md).

## Audit

What a crewmate did and who decided what, kept on the crew server in `<crewmate dir>/audit.jsonl` (mode 0600, one JSON object per line: `seq`, `ts`, `kind`, `crewmate_id`, plus the fields of the kind). Crew-wide events (a crewmate created or deleted, a group created, updated or deleted, the crew paused or resumed) go to `<hostd dir>/crew-audit.jsonl`, which outlives a deleted crewmate.

| `kind` | Written when | Fields |
|---|---|---|
| `tool_call` | the agent reports a tool call (terminal agents and headless engines alike) | `task_id`, `tool_name`, `tool_input`, `result_digest` (SHA-256 of what the tool printed, when it was known as the line was written: headless engines and a hook that reports the output; the output itself is never stored) |
| `tool_result` | omp, in a terminal, reports what a tool printed apart from the call (`tool_execution_end`) | `task_id`, `tool_name`, `result_digest`, `is_error` |
| `approval_asked` | a call is held for a person | `task_id`, `req`, `tool_name`, `tool_input`, `rail` (what forced the question, if a rail did), `rule`, `action_hash`, `expires_at`, `reasked_after_restart` and `reasked_of` (a call a restart interrupted, asked again) |
| `approval_decision` | **every** decision on a call of a crewmate that can ask, whoever made it | `task_id`, `req` (held calls), `tool`, `tool_input`, `decision` (`allow`/`deny`), `source` (`mode`, `grant`, `person`, `rail`, `policy`, `timeout`), `actor` ([who decided](#who-decided)), `device`, `wait_ms`, `rail`, `rule` (the policy rule that decided or held the call), `hash_bound` (a person's answer: `true` when it named the call it was given for, `false` when it did not, so an unbound answer is visible), `comment` |
| `approval_mode_changed` | a crewmate's mode was switched (or Bypass taken off the crew) | `from`, `to`, `device`, `actor` |
| `task_queued`, `task_started`, `task_finished` | task lifecycle | `task_id`, `source`, `prompt`; `state`, `error` and, for a quiet end, `outcome` at the end |
| `config_changed` | mode, engine, project, agent, name, role length, short replies, triggers, routines (a policy change also says `delegation_changed`) | `field`, `from`, `to` (webhook tokens are left out) |
| `knowledge_added` | a record was written: by an agent (in its crewmate's log) or by the owner | `id`, `scope`, `task_id` (an agent's), `status`, `tainted`, `bytes`, `sha`, `actor` (the text is never in the audit) |
| `knowledge_refused` | an agent's `knowledge_add` or `knowledge_retract` was refused | `scope`, `task_id`, `reason` (`policy`, `scope`, `full`, `pending`, `rate`, `empty`, `too_long`, `io`) |
| `knowledge_changed` | a record was approved, retracted, restored, rewritten or deleted (crew-wide log), or an agent retracted its own | `id`, `scope`, `action` (`approve`, `retract`, `restore`, `update`, `delete`, `agent_retract`, `writer_removed`), `rev`, `sha`, `actor`, `task_id` (an agent's) |
| `knowledge_injected` | a task started with records in its prompt | `task_id`, `ids`, `bytes`, `dropped` |
| `knowledge_policy_changed` | the write policy changed | `before`, `after`, `actor` |
| `task_refused` | the guards refused a finished task | `task_id`, `reasons` |
| `dry_run` | someone rehearsed a change on a recorded task ([Dry run](#dry-run-replay-and-the-scenario-suite)) | `id`, `replay`, `overlay`, `steps`, `changed`, `device` |
| `trigger_skipped` | the gate did not start a task for an event ([One gate in front of every start](#one-gate-in-front-of-every-start)) | `trigger_id`, `reason` (`duplicate`, `cooldown`, `rate`, `missed`, `cap`, `repo_outside_group`), and what decided it |
| `task_dropped` | an automatic start was dropped because the crewmate's queue was full | `trigger_id`, `source` (`schedule`, `interval`, `webhook`, `github`, `file`, `service`, `chain`), `cap`, `queued` |
| `file_watch_replay_truncated` | a file automation's restart for an edit stopped looking for changed files at the 20,000-entry limit | `trigger_id`, `path`, `scanned` |
| `chain_refused` | an after-crewmate automation was not fired because its crewmate was already in the chain | `trigger_id`, `from_crewmate`, `from_task`, `chain` |
| `delegation` | a crewmate delegated work ([Delegation](#delegation)) | `task_id` (the child), `from_task`, `to_crewmate`, `depth`, `wait`, `held`, `rule`, `tainted`, `budget` |
| `delegation_refused` | a delegation was refused, on the delegating crewmate | `from_task`, `to`, `reason` (`depth`, `cycle`, `policy`, `rate`, `budget`, `queue_full`, `waiting`, `no_engine`) and the numbers of that reason |
| `delegation_rules_removed` | a crewmate was deleted and the delegation rules naming it went (crew audit) | `crewmate`, `rules` (their ids) |
| `delegation_decided` | the owner answered a held delegation, on the recipient | `task_id`, `from_crewmate`, `decision` (`allow`, `deny`), `by`, `actor` |
| `refusal_overridden` | the owner accepted refused work | `task_id` |
| `capture_sandbox` | a capture's Chromium started without its own sandbox | `chromium_sandbox` (`false`), `reason`, `required` (the crew policy), `refused` (`true` when the policy required the sandbox and the capture was refused for it) |
| `hook_refused` | a request with a crewmate's own token was refused because the process that made it is not the live task its pane key names ([#951](https://github.com/codeatlasdev/atlas/issues/951)) | `code` (`crew.hook_binding.refused`), `reason` (`other_task`, `no_live_task`, `no_connection`, `several_tasks`, `other_crewmate`, `malformed_claim`, `unparsable_body` (the body is not one JSON object), `busy` (this crewmate's lookup places stayed full), `helper_busy` (the helper stayed at its cap), or `helper_error: …`), `route`, `claimed` (the task the pane named) |
| `egress_applied` | a crewmate's [egress rules](#egress-per-crewmate) were written and the set differs from the one before (policy change, task start, refresh) | `ssh`, `hosts` (`{name: [addresses]}`), `ports`, `unresolved` (names that did not resolve this time), `why` (`policy`, `task`, `refresh`) |
| `leftover_saved` | a task started and found changes or commits the last task left in the tree: they were committed on a branch | `task_id` (the new task), `branch` (`crew/<crewmate id>/leftover-<task id>`), `left_by` (the task that left them) |
| `project_prepare_failed` | the checkout of a task's project failed before the agent started (an incomplete clone is removed, so the next task clones again) | `task_id`, `error` (what to do about it is in the message) |
| `leftover_pruned` | a task started and a leftover branch was no longer kept (30 days old and its task over, or past the newest 50 of the crewmate): it was deleted | `task_id` (the task that left it), `branch` |
| `task_branch_delete_failed` | a task that ran in a worktree of its own ended and one of its own branches (`atlas/<crewmate id>/task-<task id>/<base>`) could not be deleted (a stale lock, a name the spawn helper refuses); the task end is a success anyway | `task_id`, `branch`, `error` |
| `task_unproven_ui` | a `ui` task finished without two agent captures | `task_id`, `reason`, `captures` |
| `policy_template_applied` | hostd wrote a project's policy file from a starting profile, when the project was given to a crewmate or a task of a crewmate that has it started (crew-level) | `project`, `template`, `crewmate_id` |
| `profile_blocked` | a task did not start: its project's `.atlas/crew.yaml` cannot be used, a `toolchain` program is missing or its `gate` starts with `atlas run` | `task_id`, `code` (`profile_invalid`, `toolchain_missing`, `profile_gate_queued`), `error`, `tools` (`[{tool, command}]`), `rust` (`{file, channel, toolchain, components, targets, fix}`: what the project's pin lacks in the shared Rust home) or `gate` |
| `profile_overridden` | the owner answered Override on that card | `task_id`, `code` |
| `toolchain_synced` | `atlas crew toolchain sync` installed a Rust toolchain into the shared home (crew-level; owner connections only) | `channel`, `components`, `targets`, `origin` |
| `profile_rule_ignored` | a task's profile tried to allow something (an `allow` rule): it has no effect | `task_id`, `rule`, `list`, `reason` |
| `project_profile_changed` | a finished task changed `.atlas/crew.yaml` in its own work | `task_id`, `status` (`added`, `changed`, `deleted`), `fields` |
| `devenv_call` | the agent started or stopped a service of its task's work tree (a service its profile lists) | `task_id`, `tool`, `service` |
| `devenv_denied` | a project tool was refused: no profile, no services listed, or a service the profile does not list | `task_id`, `tool`, `service`, `reason` |
| `devenv_stop_failed` | `atlas down` failed when a task ended or when hostd started | `task_id`, `error` |
| `gate_run` | a run of the profile's gate by the `gate` tool ended; in the turn or after it, hostd records it when it ends | `task_id`, `run_id`, `command`, `exit_code`, `heavy`, `log` (the stored whole output), `error` (the gate ran out of memory, was cancelled with its task, or could not start) |
| `engine_mcp_not_exclusive` | the omp binary of a crewmate has no `--only-mcp` (once per binary) | `engine`, `version`, `minimum`, `reason`, `code` |
| `engine_mcp_refused` | a task that is not the owner's was parked because of it | `task_id`, `engine`, `origin`, `version`, `code` |
| `engine_mcp_overridden` | the owner answered Override on that card | `task_id`, `engine`, `origin` |
| `secret_set` | `crewmate_secret_set` | `name` |
| `memory_changed` | `memory.md` changed: the owner's `crewmate_memory_set`, or a task whose end finds the file is not what hostd last saw | `bytes`, `sha` (SHA-256 of the file; its text is never in the audit), `actor`, `task_id` when a task wrote it, `task_ids` when tasks of the crewmate ran side by side (all of them: any may be the writer), `unattributed: true` when hostd had no earlier digest to compare with (the line says the memory had content then, not that the task wrote it) |
| `profile_changed` | the crewmate's `name` or `role` changed: by the agent (`set_profile`) or by the owner (`crewmate_update`) | `fields` (`name`, `role`), `by` (an [actor](#who-decided)) |
| `engine_login_started` | `crew_engine_login` opened a sign-in terminal (never its keystrokes); crew-level when no crewmate was named | `engine`, `by` (who asked) |
| `audit_chain_started`, `audit_chain_resumed` | a hostd found lines it did not chain at the end of a log (an older hostd's, or written by hand), or a log shorter than it left it | `sealed` (`from_seq`, `to_seq`, `lines`, `sha256` of those lines), `reason` (`unchained_tail`, `shorter`), `expected_seq`, `expected_hash`, `found_seq` |
| `audit_key_created`, `audit_key_rotated` (crew-level, durable) | the audit signing key was made, or replaced | `key_id`; `from`, `to` |
| `audit_gap` (crew-level) | the agent hub dropped events under load | `dropped` |

Crew-level kinds: `hook_binding_off` (the spawn helper cannot bind hook calls to tasks: `code`, `helper_version`, `reason`; once per start), `hook_binding_warning` (what the helper asks hostd to say about itself, such as a state file it ignored), `crewmate_created`, `crewmate_deleted`, `group_created`, `group_updated`, `group_deleted`, `paused`, `resumed`, `audit_gap`, `audit_key_created`, `audit_key_rotated`.

<a id="who-decided"></a>**Who decided.** One shape names the decider everywhere a record has to say who: the `actor` of an audit line and, in an approval record, `decided_by`: `{kind, id, device?}`. hostd has no user directory (one computer, one owner, and every channel that can answer is the owner's), so a person is always `id: "owner"` and the channel they used is the `device`:

| `kind` | `id` | `device` |
|---|---|---|
| `person` | `owner` | the channel: `desktop`, `phone:<node id>`, `telegram:<chat id>` |
| `policy` | the rule id (`default.destructive`) that decided by itself | none |
| `system` | what decided: `mode`, `grant`, `rail`, or `restart` (a wait that died with a restart of hostd) | who set it, when known (a mode a person switched) |
| `timeout` | `timeout` | none |
| `agent` | the crewmate's id: its own action (its memory, its profile) | none |

A held call a person answered under a policy rule has the person as `actor` and the rule in `rule`. Lines written before `actor` existed have `device` only.

**Who answered.** `device` is `desktop` for any client on the server's socket, which includes the CLI. A phone is `phone:<node id>`, connected straight to a hostd or through the Mac's relay to a crew server (the Mac tells the crew server whose command it forwards; only a connection that is the Mac's relay is believed); Telegram is `telegram:<chat id>`. A call a mode or a grant allowed has no `device` (a mode switch that decided a waiting call names who switched).

**Redaction.** The values of the crewmate's secrets and the hook token are replaced by `[secret:NAME]` / `[secret:hook_token]` before anything is written (the secrets are read on every write, so one set a minute ago is covered; values under 4 characters are not treated as secrets). A string over 8 KiB is cut with a marker that says how many bytes there were.

**Bounded.** A file rotates at 1 MiB (`audit.jsonl.1` … `.4`); the oldest of five is not deleted: it is compressed, off the write path, into a gzip of its own named for its first entry (`audit.jsonl.<first seq>.gz`, `crew-audit.jsonl.<first seq>.gz` for the crew-wide log), written under a temporary name and renamed, so a crash leaves a whole archive or none and one bad archive costs only itself. The newest 100 archives are kept (about 100 MiB of log, a tenth of that on disk); older ones are deleted. The live files stay at about 5 MiB, plus at most one rotated file per log waiting for its archive: a rotation that finds the previous archive of its log unfinished is skipped (the live file runs over 1 MiB for a moment and the next line tries again), so a burst cannot pile them up and no writer ever waits for an archive, its own log's or another crewmate's. If an archive cannot be written the failure is logged, the audit goes on, and the file waits for the next rotation to try again. `crewmate_audit` reads the live files; the archives are for investigations (`zcat`). Approval lines (`approval_*`) and policy changes are flushed to disk before the decision takes effect. A line that cannot be written is logged (`atlas crew logs`), never silently skipped. If the agent hub drops events under load, an `audit_gap` entry says so.

<a id="tamper-evidence"></a>**Tamper evidence.** Every line of a log carries `prev_hash`, the SHA-256 (lowercase hex) of the previous line's exact bytes without its newline (the first line has 64 zeros); a line's hash covers its own `prev_hash`, so one edited, removed, added or reordered line breaks the chain **at that line**. There is no canonical form to get wrong: `sha256sum` checks it. One chain per log: each crewmate's `audit.jsonl`, `crew-audit.jsonl` and the log of what paired phones commanded (`mobile/audit.log`). The chain runs across rotation, archives and restarts, and is always on (no switch: a silent off would be one more way to hide an edit). hostd numbers, chains and writes each line under the log's lock (and a lock file beside it, `audit.lock`, which orders the old daemon and its successor in a live upgrade); only the flush to disk happens after it.

- **An older hostd** appends lines without `prev_hash`. They are a named, *unchained* segment: verification says where the chain stops (`partial`), and the first line the newer hostd writes after them (`audit_chain_started` or `audit_chain_resumed`, with a `sealed` digest of those lines) covers them from then on. A crash mid-write leaves a fragment the next line steps over (`torn`, not a break).
- **Verify** on the server: `atlas crew audit verify <ssh-target> [--crewmate ID] [--crew] [--mobile] [--archives] [--json]` runs as the crew user, works with hostd stopped, lists *every* failing pair (`changed`, `missing_lines`, `inserted`, `sealed_mismatch`) and exits `0` intact, `1` a chain broke, `3` no break but unchained lines, `4` a signature or key problem. The desktop (Settings → Audit → **Verify chain**) and the phone (crewmate → Audit) show the same.
- **Pins.** The chain cannot see its own tail, and whoever holds the crew user can rewrite a log and re-chain it from the edit on. So **the owner's machine remembers heads**: on every sync the desktop, the phone and the CLI ask for the head (`seq` and hash) of **every** log (`crew_audit_head {all}`), give back the heads they remember (in batches of 64, at most 8 per log), and hostd returns **the raw lines of each log from the remembered line to the head**, a page of at most 400 lines or 256 KiB at a time. The client checks them itself and never believes the server's own verdict: the remembered line is there with the remembered hash, every next line is the next `seq` and names the hash of the one before (a line with the link taken off after a chained one is a change), the line at the head's `seq` is the head, and a page that stops short is followed with the next one (from its last line) until the head, so a log that grew a lot, or that a crewmate padded, is read in more pages, never `too_long` on its own (that is left for a page that gets nowhere, or that is shorter than a page while saying there is more: a server that answers a line at a time must not be able to keep a pin short of the tail). One sync reads at most 32 pages or 8 MiB of proof of a log, and 32 MiB of all of them (the bound on what one pin can cost the server and a phone's data); what it proved by then, checked here, becomes the pin and the next sync goes on from it, so a log thousands of lines past the pin, or one an owner did not look at for days, is proven over a few syncs with no Accept. A log that stays in that state for three syncs, for a day, or whose gap to the head does not shrink (a writer that outpaces the client, or a server that crawls) shows a **behind** chip (nothing to accept: it goes away when the proof catches up) and the desktop sends one notification when it first becomes behind (the phone has no local notification), and `atlas crew audit verify` exits `3`, never `0`, while any pin is only partly proven. **A pin that gets no answer, or no head, is a change** (a server that wants a pin gone only has to leave it out), and so is `no_log` unless the crew log, checked against its own pin and only up to its head, carries the `crewmate_deleted` line of that crewmate whose `audit_head` is the pinned line or a later one; a log dropped that way is remembered, and one that comes back is a change, not a new log to pin, and the drop is **said** (a `no_log` is matched against the `crewmate_deleted` lines proven so far, even while the crew log is only partly proven; a line is kept only for a crewmate whose log is not there, is dropped once it has matched, and is dropped when that log shows a head again; a deletion line for a crewmate whose log is still there is **false**: it is never kept, never used, and the desktop and the CLI say so loudly with a notification, the phone on its audit screen) ("crewmate X was deleted; its log is no longer pinned", for a week on the desktop and the phone, in the output of `atlas crew audit verify`), louder when the deletion names a later line of the log than the pinned one, because lines this machine never checked went with it. That last case is the residual of this defence: someone with the crew user can write a chained `crewmate_deleted` line that names a later `audit_head` and keep the log gone, and the pin goes; it cannot be told from a real deletion by the lines alone, which is why it is never silent; a log the server has but cannot read is `shorter`, never `no_log`. A cut tail, a re-chained log or an edited line fails the pin; so does a pinned line older than anything the server keeps (`aged_out`: it may be retention or a log rewritten from just past the pin, so it is reported, never re-pinned in silence). The signing key is pinned too: another key is a change. A failure is a loud chip, one desktop notification, and the warning stays until you choose **Accept the new history**, which first shows each log, the pinned line and hash, why it failed and the head it would pin, and asks you to confirm; the pin becomes the head you were shown (the next sync proves from it), the computer keeps a short history of what it accepted, and the server writes `audit_history_accepted {by, log, pinned_seq, pinned_hash, new_head}` (or `audit_key_accepted {by, key_id}`) into the crew log through `crew_audit_accept`, only when the log exists (or is a crewmate the crew log says was deleted) and the head is one of its lines, or the key is the one it signs with now, and at most 10 a minute per origin (a crewmate that reaches the socket as the same user comes in as `desktop` and can use them up: the warning stays, so it fails safe) (owner only: a crewmate is refused, a phone needs `act`). The phone shows the same and has no local notification. `atlas crew audit verify` keeps the same pins in `~/.atlas/crew-audit-pins.json`, with the key fingerprint of each server, and exits `1` on any of them; `atlas crew audit accept <ssh-target> [--log LOG]… [--yes]` lists what failed, asks, records it on the server and re-pins. If hostd finds the log shorter or longer than it left it, or another line at the end it knows, it writes an `audit_chain_resumed` line (`reason: rewritten` when the line at its last `seq` has changed or the last line is numbered implausibly far ahead; the chain then goes on from hostd's own last line) so a rewrite behind its back is a line in the log too; a write that went on without the file lock, or after failed writes, leaves `audit_lock_skipped` / `audit_write_failed` with the count.
- **Signing key.** One ed25519 key per crew server, made on first use (`audit_key_created`), in `<hostd dir>/audit-key.json` (mode 0600, written atomically by hostd, same custody as `github-app.json`; never a reply, never `crew export`, never the audit). A crewmate with its own user cannot open it; **one that runs as the crew user can, like `hostd.token`**, and the verify output and the desktop say so. `atlas crew audit key <ssh-target> [--allowed-signers] [--rotate]` shows the public half (`--rotate` keeps the old public half and drops the old secret half). Signatures are OpenSSH `sshsig` (namespaces `atlas-audit` for exports and `atlas-audit-head` for heads), so `ssh-keygen -Y verify` checks them.
- **Export** for an incident review: `atlas crew audit export <ssh-target> [-o FILE] [--crewmate ID] [--crew] [--mobile] [--since T] [--until T] [--with-content [--task ID]] [--archives] [--countersign KEY]` writes one `.atlas-audit` text file: a header (server, key, window, one entry per log with its head), the lines of each log, `## end`, and the server's signature over every byte before it (your own `--countersign` key adds a second one, over the same bytes). By default **no line carries its content**: each is an `#elided` envelope (who, what kind, which task and rule, when, the hash of the original) chosen by an allowlist, and the chain still runs through it; `--with-content` keeps the lines verbatim after a second check against the secrets that exist now (a line that still holds one is elided and listed in the header), and `--task` limits content to one task. Redaction knows exact values only (a secret split, encoded or paraphrased passes, as in the audit itself). A broken log is exported as it is, with its status.
- **Verify an export on another machine**, no atlas needed (`allowed_signers` is `atlas crew audit key <ssh-target> --allowed-signers`, taken from the server, not from the file):

  ```sh
  sed '/^-----BEGIN SSH SIGNATURE-----$/,$d' report.atlas-audit > body
  awk '/^-----BEGIN SSH SIGNATURE-----$/{n++} n==1{print} /^-----END SSH SIGNATURE-----$/&&n==1{exit}' report.atlas-audit > sig1
  ssh-keygen -Y verify -f allowed_signers -I atlas-crew -n atlas-audit -s sig1 < body
  awk -v l=crew '$0=="## log "l{on=1;next} /^## /{on=0} on' body | { prev=""
    while IFS= read -r line; do j=${line#'#elided '}; p=$(printf %s "$j" | jq -r .prev_hash)
      [ -z "$prev" ] || [ "$p" = "$prev" ] || { echo "break before seq $(printf %s "$j" | jq -r .seq)"; exit 1; }
      case $line in '#elided '*) prev=$(printf %s "$j" | jq -r .hash);; *) prev=$(printf %s "$line" | sha256sum | cut -d' ' -f1);; esac
    done; }
  ```

  With atlas: `atlas crew audit verify --file report.atlas-audit --key <public key | file | SHA256:fingerprint>` (also checks every log, the header against the body and a countersignature; exit `0` verified and trusted, `1` a chain or the header broke, `3` unchained lines, `4` the signature does not verify or the key is not trusted). A signature proves the file is whole and was made by the holder of the key in it; it proves nothing about that key until you know it independently. An export of envelopes proves "the server said so": only lines with content have their hashes recomputed.
- **What this does not do.** It detects; it does not prevent. A rewrite by whoever holds the crew user is visible only against a pin or your countersignature; a cut tail while hostd was stopped likewise. When archives age out (100 per log) the oldest line kept becomes the start of the log (`complete_from_start: false`). `ts` is the server's clock. The desktop and phone show a log through `crewmate_audit`, which re-serialises lines: only the files and an export can be checked against `prev_hash`. Lines an older Atlas wrote are sealed by the first line of the new one: if the oldest lines of such a log are gone (retention, or someone removed them) the seal cannot be checked on what is left, and the log reads `partial` (`seal_unverifiable`), never `ok`. A chained line that someone with the crew user appends after hostd's last line is taken in like a live upgrade's (it cannot be told from one); a forged line there is visible only to a pin taken before it. `key_id` in a signed head is informational for the pins: they are hashes, and the signature matters for exports (`--key`).


Read it with `crewmate_audit` and `crew_audit` (Mobile scope `read`); Atlas Desktop shows it under a crewmate's settings → **Audit** (filter by tool calls, approvals, tasks or settings; copy one entry or everything shown). Atlas Mobile has one too: a crewmate's profile → **Audit** and the Crew tab's options → **Crew audit** list the newest 200 entries (scope `read`); a crewmate's can be filtered by Tool calls, Approvals, Tasks or Settings, the crew-wide one has no filter, and tapping an entry opens the whole record with **Copy**.

## Troubleshooting

| Symptom | Cause and fix |
|---|---|
| `crewmate_*` commands answer `this computer is not a crew server (atlas crew install)` | hostd runs without `ATLAS_CREW_HOST=1`. The unit sets it; do not run `atlas hostd` by hand on a crew server |
| `info.caps` has no `"crew"` | same cause; clients check this before showing the Crew UI |
| `atlas crew install` stops with `<unit> is masked on the server and Atlas could not unmask it` | The unit is a symlink to `/dev/null` (`systemctl mask`) and the install's `sudo systemctl unmask` was refused. Run the command it prints (`sudo systemctl unmask <unit>`) on the server, then run the install again. When the unmask works the install does it itself and says `<unit> was masked: unmasked it and wrote the real unit` |
| Approval prompt is denied at once | nobody can answer right now: no connected desktop client or phone, and no linked Telegram chat ([Approvals](#approvals)) |
| An `ask` crewmate never asks | check its approval really is `ask` (a GitHub or webhook task asks too, see [Automations](#automations)), and that someone can answer ([Approvals](#approvals)). A terminal `codex` or `opencode` agent asks through its own hook only where `atlas setup` registered it; a headless one asks through hostd's gate ([Engines behind the gate](#engines-behind-the-gate)) |
| `could not connect … over SSH` | SSH itself failed (refused, timeout, key rejected), not the server's OS; fix SSH first |
| `sudo … asks for a password` | grant passwordless sudo, or run the install from Atlas Desktop (it sends the password with every privileged call, so Ubuntu's per-terminal sudo cache cannot lose it) |
| Uninstall says a crew user is still in use | uninstall checks first and removed nothing: close Atlas Desktop and any ssh session or process running as the crew user, run it again |
| Uninstall says it needs a decision | no terminal and no `--yes`: run it in a terminal, or pass `--yes` after `atlas crew export` |
| Export or import says the server's atlas is too old | `atlas crew install <ssh-target>` updates the server's binary, then retry |
| A first task shows `Downloading <repo>…` | the project clones before the task starts; a missing folder is refused when you set it |
| Old `atlas bot` command in a script | still works; switch to `atlas crew` when convenient |

### Add a crew server fails

The form of Atlas Desktop says what failed and links here; the same rows apply to `atlas crew install`.

| What the screen says | Cause and fix |
|---|---|
| The server **refused the key** `<path>` | the server does not have that key in `~/.ssh/authorized_keys`. Sign in with the **password** once (Atlas adds the key), choose another key, or add the public key yourself. A key with a passphrase has to be loaded in `ssh-agent` first |
| This server **does not accept passwords** | `sshd` only lists `publickey`. Use the SSH key method; someone with access has to add this computer's public key first |
| The server did not accept that password | wrong password (caps lock?). The password is used once and never stored |
| This user **asks for a password for sudo** | the install needs sudo. Type the sudo password when the form asks (it is used for this install only) or grant passwordless sudo |
| `Failed to enable unit … is masked` (#518) | `atlas-crew.service` is masked (a symlink to `/dev/null`). The CLI prints the fix: `sudo systemctl unmask atlas-crew.service` on the server, then retry |
| No **systemd** (`systemd is not running as PID 1`) | the server is a container or uses OpenRC/runit. A crew server needs a systemd host |
| **OpenSSH Client** is not installed (Windows) | Settings → System → Optional features → Add a feature → OpenSSH Client, or `Add-WindowsCapability -Online -Name OpenSSH.Client~~~~0.0.1.0` in an administrator PowerShell |
| The server's identity changed (**host key** verification failed) | the server was reinstalled, or someone is in between. If expected, forget the old key: `ssh-keygen -R <host>`, then retry |
| Cannot reach the host / did not answer / name does not exist | check the address and port, that `sshd` runs, firewalls and VPNs |

Logs: `atlas crew logs <ssh-target> -f`. State: `atlas crew status <ssh-target>`.

## Crewmate look

Every crewmate is an animated character built from the Atlas globe: it blinks, glances around, breathes, hops when it needs you and dozes when offline. You pick its look in **Customize look** (new-crewmate dialog, or click its avatar in settings). Source of truth: `apps/desktop/src/lib/crew/look.ts`.

Editor layout: a large live preview that pops on every pick, preview-state buttons, **Randomize** (all rows at once, animated, not a hard cut), **Role kits**, then one row per part. Each row shows its label and the chosen name; tiles tint when selected; the first tile of every row is **None** except Color. A pick animates on (hat drops with a bounce, outfit wipes on, tool is tossed into the hand, eyewear snaps on).

| Row | Options | Default |
|---|---|---|
| Color | 9 swatches (Atlas blue `#3d5bff` first) plus a custom hex | stable pick from the crewmate id |
| Eyes | Round, Dots, Happy, Visor, Cyclops, Sleepy | Round |
| Hat | None, Straw hat, Cap, Beanie, Top hat, Crown, Party, Wizard, Headphones, Antenna, Map bicorne, Bandana | Straw hat |
| Tool (right hand) | None, Compass, Spyglass, Wrench, Quill, Magnifier, Megaphone, Map pin, Lantern | None |
| Outfit | None, Scarf, Captain coat, Tool apron, Satchel, Tie | None |
| Eyewear | None, Eyepatch, Monocle, Glasses, Sunglasses, Goggles | None |

- **Straw hat** (default): wide flat brim, woven texture, a band in the crewmate's accent color (never red), a thin globe-meridian arc on the crown, a slight tilt with a secondary idle brim-tip animation. Scales from 24 to 140 px.
- **Role kits** set hat, tool, outfit and eyewear in one click and keep color and eyes: Captain, Sales, Reviewer, Lookout, Scribe, Lighthouse keeper.
- Tools and outfits draw from 40 px up; list icons stay a clean face. Eyewear follows the gaze at every size. While working, each tool has its own gesture (the wrench turns, the quill scribbles, the spyglass sweeps), driven by a spring rig (`rig.ts`). Preview: `/crew-demo` in dev.
- Persisted and remote looks are untrusted: `normalizeLook` keeps every valid field and replaces each invalid one with the default for that crewmate. Clients own the catalogue, so an unknown id renders as the default.
- hostd stores the look on the crew server and returns every field in `crewmate_list` (`color` as `#rrggbb`; `eyes`, `hat`, `tool`, `outfit`, `face` as `[a-z0-9_-]`, 1 to 24 characters), so a look picked on one client shows on all of them.

## End-to-end test on real systemd

`crates/atlas-cli/tests/crew_install.rs` runs `atlas crew install` against a simulated server (fake `ssh`, `sudo`, `systemctl`), which pins what the CLI sends. It cannot say that the units start, that `useradd` and `nft` do what the scripts expect, or that a cancelled task leaves no process behind. `scripts/crew-e2e.sh` does, on a real systemd Linux, and the workflow `.github/workflows/crew-e2e.yml` runs it (by hand, nightly, on pull requests that touch `crates/atlas-host/src/crew/**`, `crates/atlas-cli/src/commands/crew/**` or the test itself, and as a reusable workflow for `release.yml`).

The server is a privileged Ubuntu 24.04 container with systemd as PID 1 and sshd on a non-default port (`scripts/crew-e2e/Dockerfile`: sudo, curl, tar, git, nftables, an admin user with passwordless sudo, nothing of Atlas). The client is the `atlas` CLI built from the commit plus hostd's own protocol over an `ssh -L` socket tunnel as the crew user, the path Atlas Desktop uses. The only fake is the agent: `scripts/crew-e2e/fake-claude.sh` stands in for `claude` in `/usr/local/lib/atlas-crew/engines` and prints the JSON result the engine module reads, so no API key is needed. In order:

| Step | Asserts |
|---|---|
| `atlas crew install --port … --yes --binary` (twice) | reports the crew server ready; `atlas-crew.service` and both helper sockets are active; `atlas.prev` exists after the second run; `atlas crew status` says up to date; the caller's key lets ssh in as `atlas-crew`; hostd answers `info` with the `crew` capability |
| a crewmate and a task | the crewmate gets its own Linux user and work dir; the task ends `done` with the fake engine's result, timestamps and no error; the result is in `tasks.jsonl` and the audit log is not empty |
| an engine that exits 1 | the task ends `failed` with an error |
| a hanging task, `crewmate_cancel` | the engine's child (`sleep`) runs as the crewmate's user, then the task is `cancelled` and no process of its tree is left (#290) |
| a hanging task, `atlas crew pause` | the task is `cancelled` with error `paused` and its tree is gone; a task sent meanwhile stays `queued`; after `atlas crew resume` it runs to `done` |
| `systemctl restart atlas-crew` in the middle of a task | the task finishes `done`, marked `resumed` with one restart, and the run the restart cut is not left running (#199) |
| per-crewmate egress (root only) | with two public-looking addresses on the server's loopback, a crewmate whose policy denies SSH cannot open TCP 22 and cannot reach a denied host (by name), while another crewmate reaches both; the rules survive a restart of the provisioning service; an automatic trigger denies SSH by default |
| the capture proxy and its limits (root only) | a capture of the denied host and of port 22 is refused; through A's own proxy a `CONNECT :22` and a CONNECT to the denied host get `403` while an allowed host connects; no crewmate can bind a proxy port (47640-47671); three parallel captures of one crewmate run at most two together |
| the capture runner as the crewmate (root only) | a stand-in runner started through the helper runs as the crewmate's uid, cannot read another crewmate's `secrets.json`, is in its memory leaf, loads the crewmate's own page through the proxy and cannot connect to loopback directly; another crewmate is refused at that proxy; nothing is left in the crewmate's tree |
| a real Chromium (root only) | `atlas crew browsers install` runs as the product runs it (Node 22 in the image, the apt lists kept like a VPS's, Playwright's browsers cached in CI by the pinned version) and replaces the stand-in with the real `runner.mjs`; then one capture of a page of the crewmate's own loopback server whose script tries `fetch` and XHR of another crewmate's `secrets.json` (the crew store's and `/var/lib/atlas-cm/<id>/`) and `memory.md`: every Chromium process runs as the crewmate's uid and the page reads nothing; a Chromium started by hand as the crewmate shows its own `file://` file and gets `ERR_ACCESS_DENIED` for the other's `secrets.json`. The sandbox is asserted by the tool's report, the `--no-sandbox` flags and the renderer's seccomp mode, and, when the runner's Ubuntu 24.04 kernel refuses it, the fallback is audited once as `capture_sandbox {chromium_sandbox: false}` and a capture under `capture_sandbox: required` fails with the policy's message and the sysctl fix, no screenshot and no browser left, and is audited once with `refused: true` (#948) |
| `atlas crew export`, then `atlas crew uninstall` | the archive starts with `manifest.json` and holds the crewmate and its history, no `secrets.json`; uninstall with no terminal and no `--yes` refuses and changes nothing; with `--yes` it reports what it deleted and leaves no user, group, unit, file, socket, firewall table or process of the crew server |

Any failed check fails the job. The server's journal, `hostd.log`, process list, `nft` ruleset and crewmate files are uploaded as the `crew-e2e-server-logs` artifact, also on failure. Locally you need docker, ssh, jq and python3: `cargo build -p atlas-cli && scripts/crew-e2e.sh` (`CREW_E2E_KEEP=1` leaves the container to poke at). The test never touches `~/.ssh/config`: ssh runs through a shim that adds its own config and key.

## Code map

For contributors. One concept per file; the module doc comment at the top of each file says what it owns.

| Layer | Where | Owns |
|---|---|---|
| hostd (crew server and Mac) | `crates/atlas-host/src/crew/` | command routing (`mod.rs`) to `handlers/` (crewmates, tasks, settings); `hub.rs` (the crew hub); `store/` (on-disk types, the old-layout migration, `archive.rs`: the export/import archive); `attachments.rs` (images on a task: caps, the by-the-bytes type check, safe names, storage, the agent's copy, chunked upload and fetch); `voice/` (dictation: `audio` the upload, the 300 s cap and its deletion, `engine` whisper.cpp and the hosted endpoint, `vocab` hints and replacements; Telegram's side is `telegram/voice_notes.rs`); `journal/` (the tool-call journal: `classify`, `feed`, `recovery`); `devenv/` (a task's services and port offset, the stop at its end, the gate through the heavy queue); `store/review.rs` and `runner/review.rs` (the review of a finished task); `runner/` (one task: queue, `pty`, `conversation`, `prompt`, `action`, `outcome`, `summary`, `recover` for tasks a restart interrupted, `uncertain` for the calls it left open, `guard`/`gate`/`tape` for the guards against the agent); `events.rs` (every push event, one builder each); `pane.rs` (the `crew:` pane key); `engine/` (omp, claude, codex, opencode); `triggers/` and `schedule.rs` (automations); `github/` (`gh` login and API; `github/app/`: the GitHub App, see [GitHub App](#github-app)); `telegram.rs`; `push.rs`; `project.rs` (checkout); `mcp.rs` (`atlas-crew-mcp`); `locate/` (the `locate` tool: `route.rs` URL path to route files per framework, `rank.rs` the page's element boxes and their ranking, `mod.rs` the request, the `dom: true` capture and the mapping to source); `capture/` (the `capture` tool: `spec.rs` request and report rules, `detectors.mjs` + `detectors.rs` + `fixtures/` the temporary UI detectors, `runner.mjs` the embedded Playwright script, `package-lock.json` the lock `npm ci` installs from); `uigate/` (the `ui_gate` tool: plan per change, rerun failures, regressions); `relay/` (phone to crew server); `tests/` (integration tests by area, shared helpers in `tests/fixture.rs`) |
| hook routes | `crates/atlas-host/src/agents/hook_server.rs` | `/crew/<id>/ask`, `/crew/<id>/set_profile`, `/crew/<id>/capture`, `/crew/<id>/locate`, `/crew/<id>/ui_gate`, `/crew/<id>/set_ui`, `/crew/<id>/dev`, `/crew/<id>/gate`, `/crew/<id>/hook/<token>` |
| CLI | `crates/atlas-cli/src/commands/crew/` | `atlas crew install\|update\|uninstall\|export\|import\|status\|logs\|login\|pause\|resume\|pair\|browsers\|voice`; the unit text, migration plan, release asset per architecture, update/rollback scripts and the health decision (`binary.rs`), the export/import/uninstall scripts and decisions (`transfer.rs`), the capture browsers install/status scripts (`browsers.rs`) and the reader of Playwright's dependency report that builds the one root `apt-get` (`apt.rs`) are pure functions with tests |
| Desktop backend | `crates/atlas-desktop/src/crew.rs` | the server registry (`crew-servers.json`), `crew_servers_*` (`crew_servers_set_admin` keeps the admin address), `crew_server_install`, `crew_browsers_status`, `crew_browsers_install`, `crew_agent_*` Tauri commands |
| Desktop UI | `apps/desktop/src/lib/crew/` and `apps/desktop/src/lib/stores/crew.svelte.ts` | workspace, board, editor, settings, onboarding, automations, the look catalogue |
| Mobile | `apps/mobile/lib/features/crew/` | crew tab, chat, profile, automations, relay transport |
| Push relay | `services/push-relay/` | the optional relay |

**Wire naming rule.** An operation on one crewmate is `crewmate_<verb>` (`crewmate_create`, `crewmate_task`, `crewmate_triggers_set`); a crew-level operation is `crew_<verb>` (`crew_settings_get`, `crew_github_login_start`, and the phone relay's `crew_servers`, `crew_call`, `crew_event`). Push events follow the same rule (`crewmate_updated`). JSON fields use `crewmate_id`, and lists use `"crewmates"`. Desktop Tauri commands are `crew_servers_*`, `crew_server_install`, `crew_browsers_*`, `crew_agent_*`. PTY pane keys are `crew:<crewmate id>:<task id>`.

**On disk** (`<hostd dir>` is `~/.atlas` on a Mac, `<crew home>/.atlas` on a crew server):

```text
<hostd dir>/crew.json                  crew-level settings
<hostd dir>/groups/<group id>.json      a crew group (0600): id, name, projects, created_at
<hostd dir>/groups/<group id>/          what a group owns beyond a few keys: instructions.md, secrets.json (0600), defaults.json, status.json
<hostd dir>/groups/<group id>/teams/<team id>.json   a team of the group (0600): id, name, mission, created_at
<hostd dir>/crew/policy/teams/<team id>.json   a team's policy (rules, budget)
<hostd dir>/crew-audit.jsonl            crew-wide audit (crewmates created/deleted, groups created/updated/deleted, pause/resume)
<hostd dir>/audit-key.json                the server's audit signing key (0600, hostd only; never exported)
<hostd dir>/capture/                      package.json, package-lock.json, runner.mjs, detectors.mjs, node_modules/playwright, browsers/ (atlas crew browsers install)
<hostd dir>/crew/<crewmate id>/
    crewmate.json                      definition (0600)
    group.json                         the crewmate's group (`{"group": "<id>"}`); absent in the default group
    org.json                           its team, reports_to and charter (`{team?, reports_to?, charter?}`); absent: none
    tasks.jsonl                        task log: a full record per state change (last one per id wins) plus one `{"step_of", "step"}` line per live step; compacted to one record per task once it has doubled past 4 MiB
    tasks.idx                          the task log's index (order and latest state per task, plus a fingerprint of the log), so a restart parses only what was appended since; a missing or mismatching one is rebuilt from the log
    attachments/<task id>/<name>       a task's images (0600): sent with it, or screenshots the agent took (`capture`)
    uploads/<upload id>/               pieces of an image on its way to a task (removed when the task takes it, or after 1 hour without a piece)
    memory.md                          memory, 64 KiB max
    session.json                       agent session to resume
    secrets.json                       secrets (0600)
    usage.jsonl                        per-task usage records; past 1 MiB it is rotated into usage-<YYYY-MM-DD>.jsonl.gz (the day of its newest record), 400 rotated files kept; usage totals sum all of them
    audit.jsonl (+ .1 … .4, .<n>.gz)   append-only audit, rotated at 1 MiB; the oldest rotated file is archived as audit.jsonl.<first seq>.gz
    approvals.jsonl                    the record of each held approval (asked, decided, expired), see Approval records
    ui-gate/<task id>/                 the UI gate's shots and ui-gate.json
    devenv/<task id>.json              a running task's dev environment (its port offset, whether it started services), removed when the task ends; a leftover is stopped at the next start
    dom/<task id>/                     element boxes of `capture {dom: true}` (JSON, one per combination)

    work/                              git worktree of the project
    <trigger id>_seen.jsonl            GitHub events already handled (newest ids kept, 256 KiB max)
<hostd dir>/projects/<slug>/           shared clone per Git project
~/.atlas/desktop/crew-servers.json     Atlas Desktop's list of crew servers ([{host, name, admin?: {target, port?}}])
```

The `*.jsonl` logs are crash safe: readers go line by line and decode lossily, so a torn line or a byte that is not UTF-8 costs that one record and never the ones after it; a writer first ends a torn final line, so the next record is not glued onto it; `tasks.jsonl` is read through an in-memory index (the file is parsed once per process, then only what was appended), so listing crewmates and the 30 s cancel check read nothing from disk; files written atomically (`crewmate.json`, `crew.json`, `secrets.json`, a compacted log) are flushed to disk, and their directory, before the rename. A line a version cannot read is kept by compaction, not dropped.

Tests that pin the contract: Rust tests write the JSON fixtures from the real serializers (`UPDATE_FIXTURES=1 cargo test -p atlas-host`) into one folder, `testdata/crew/` (`crewmate_list.json`, `crewmate_tasks.json`, `crewmate_task_summarized.json`, `crewmate_task_resumed.json`, `crewmate_task_review.json`, `crewmate_task_event.json`, `crewmate_task_attachments.json`, `crewmate_task_prove_ui.json`, `task_actions.json`, `crew_engine_status.json`, `crew_engine_login.json`, `crew_telegram_status.json`, `crew_voice.json` and the rest); Rust, the desktop and the phone read the same files from there, so a field renamed on one side fails on the other. Never edit a fixture by hand.

## Reference

### Environment

| Variable | Where | Effect |
|---|---|---|
| `ATLAS_CREW_HOST=1` | the unit | turns on the crew subsystem; without it every `crewmate_*` and `crew_*` command errors |
| `ATLAS_HOSTD_IDLE_SECS=never` | the unit | disables hostd's idle exit so the service stays up |
| `ATLAS_PUSH_RELAY` | the unit | `off` disables push; a URL selects a self-hosted relay (the app's build must use the same one) |
| `ATLAS_CREW_BINARY` | your machine | same as `atlas crew install --binary` |
| `ATLAS_CREWMATE_ID` | inside a task | the crewmate running it (read by `atlas-crew-mcp`) |

### The systemd unit

```ini
[Unit]
Description=Atlas Crew (atlas hostd)
After=network-online.target
Wants=network-online.target
[Service]
User=atlas-crew
Environment=ATLAS_HOSTD_IDLE_SECS=never
Environment=ATLAS_CREW_HOST=1
Environment=PATH=<home>/.atlas/bin:<home>/.bun/bin:<home>/.local/bin:<home>/.opencode/bin:<home>/.npm-global/bin:/usr/local/bin:/usr/bin:/bin
ExecStart=/usr/local/lib/atlas-crew/atlas hostd
Restart=always
RestartSec=5
NoNewPrivileges=true
ProtectSystem=strict
ProtectHome=read-only
ReadWritePaths=<home> -/var/lib/atlas-cm
PrivateTmp=true
ProtectKernelTunables=true
ProtectControlGroups=true
RestrictSUIDSGID=true
MemoryMax=80%
TasksMax=4096
[Install]
WantedBy=multi-user.target
```

`User=` is `atlas-bot` and `<home>` is `/var/lib/atlas-bot` on a server that already had that user.

What the hardening does, and what it costs (every directive exists in systemd 245, Ubuntu 20.04, the oldest server the installer accepts):

| Directive | Effect |
|---|---|
| `ProtectSystem=strict` | the whole filesystem is read-only except `ReadWritePaths` and `/dev`, `/proc`, `/sys` |
| `ProtectHome=read-only` | `/home`, `/root` and `/run/user` are read-only: a crewmate cannot change other users' files there |
| `ReadWritePaths=<home> -/var/lib/atlas-cm` | the crew home stays writable, wherever it is, and so does the crewmates' parent directory when [isolation](#one-linux-user-per-crewmate) made one (`-`: no error when it does not exist). Everything agents install lives inside it and is on `PATH` (`~/.atlas`, `~/.bun`, `~/.local`, `~/.opencode`, `~/.npm-global`), so agents keep working |
| `ProtectKernelTunables=true`, `ProtectControlGroups=true` | `/proc/sys`, `/sys` and the cgroup tree are read-only |
| `RestrictSUIDSGID=true` | the service cannot create setuid or setgid files |
| `MemoryMax=80%` | the service (hostd and every agent under it) is killed by the kernel past 80 % of the server's memory, instead of taking the host down. Needs cgroup v2 (the default since Ubuntu 21.10, Debian 11); on cgroup v1 the limit is ignored |
| `TasksMax=4096` | at most 4096 processes and threads, which stops a fork bomb. A very parallel build can hit it: raise it with a drop-in (`systemctl edit atlas-crew`) |

To change a limit without reinstalling, use a drop-in; `atlas crew install` rewrites the unit file but not `/etc/systemd/system/atlas-crew.service.d/`.

### Protocol commands

Same NDJSON socket as every hostd command (`~/.atlas/hostd.sock`, or the crew server's). Clients check `info.caps` for `"crew"` first.

| Command | Args | Reply |
|---|---|---|
| `crewmate_list` | `{}` | `{crewmates:[…], paused}` |
| `crewmate_pause`, `crewmate_resume`, `crewmate_archive` | `{id}` | `{id, status}` (`active`, `paused`, `archived`); see [Pause and resume](#pause-and-resume). Pushes `crewmate_updated`; cap `crewmate_status`, Mobile scope `act`; a crewmate's own process is refused |
| `crew_pause`, `crew_resume` | `{}` | `{}`; see [Pause and resume](#pause-and-resume). Pushes `{"ev":"crew_paused","paused":bool}` (Mobile scope `read`: it carries no tool input) |
| `crewmate_create` | `{name, role, agent, approval?, mode?, workdir?, look?, engine?, project?}` | the crewmate; without `mode` (or the legacy `approval`) it starts in the crew's `default_approval` (`bypass` for an engine that cannot ask) |
| `crewmate_update` | `{id, name?, role?, agent?, approval?, look?, spoken_replies?, …}` | the crewmate; `spoken_replies` asks its agent for a `spoken:` line ([Spoken replies](#spoken-replies)) |
| `crewmate_set_approval` | `{id, mode}` (`ask`, `edits`, `bypass`) | the crewmate; owner clients only (Mobile scope `approve`); coded refusals `crew.approval.bypass_disabled`, `crew.approval.unsupported_engine`, `crew.approval.forbidden`; see [Permission modes](#permission-modes) |
| `group_list` | `{}` | `{groups:[{id, name, projects, created_at, members:[crewmate id], status}]}`, oldest first; `status` is `active` or `paused` (cap `group_status`); cap `crew_groups`; Mobile scope `read` |
| `group_create`, `group_update`, `group_delete` | `{name, projects?}`, `{id, name?, projects?}`, `{id}` | the group, the group, `{}`; coded `crew.group.name_taken`, `crew.group.not_found`, `crew.group.not_empty`, `crew.group.forbidden`; `crewmate_update`, `crewmate_triggers_set` and `crewmate_set_group` add `crew.group.project_outside`; Mobile scope `act`; push `{"ev":"group_changed","group_id"}` (scope `read`) |
| `group_pause`, `group_resume` | `{id}` | the group, with its `status`; see [Pause and resume](#pause-and-resume). Coded `crew.group.not_found`, `crew.group.forbidden`; push `group_changed`; cap `group_status`, Mobile scope `act` |
| `crewmate_set_group` | `{id, group?}` | the crewmate; `group` absent or `null` is the default group; Mobile scope `act` |
| `agent_approve` | `{pane, req, allow, scope?, comment?, action_hash?}` | `{}`; `scope` is `once` (default) or `task`; `comment` reaches the agent; a hash that is not the waiting call's is refused with `crew.approval.stale` |
| `agent_approve_voice` | `{pane, req, transcript, lang?}` | `{verdict, comment?, reason?}`; Mobile scope `approve`. See [Voice answers to cards](#voice-answers-to-cards) |
| `crewmate_action_answer_voice` | `{id, task, transcript, lang?}` | `{verdict, choice?, reason?}`; Mobile scope `act` |
| `crewmate_delete` | `{id}` | `{}`; cancels running and queued tasks and waits for the running turn to end, removes the Git worktree and the `atlas/<id>/…` branches from the shared clone, then the crewmate's directory. A turn that still writes afterwards is refused, so the directory is not recreated |
| `crewmate_task` | `{id, prompt, source, tz?, attachments?, ui?, dictated?}` | `{task}`; `ui: true` makes it a [UI task](#ui-tasks-and-proof); `dictated: true` tells the agent the prompt was dictated ([Dictation](#dictation)); `attachments` is up to 4 images, `[{name, data_b64}]` or `[{name, upload}]`, see [Images on tasks](#images-on-tasks) |
| `crewmate_attachment_put` | `{id, upload, seq, data_b64, last?}` | `{staged, last}`; one piece (at most 512 KiB raw) of an image too big for a protocol line, pieces in order from `seq` 0. Mobile scope `act` |
| `crewmate_attachment` | `{id, task, name, offset?, limit?}` | `{name, mime, bytes_len, offset, data_b64, last}`; one piece (at most 512 KiB raw) of a stored image, `name` being one of the task's `attachments`. Mobile scope `read` |
| `crewmate_tasks` | `{id, limit?}` | `{tasks:[…]}` newest first, default 50 |
| `crewmate_cancel` | `{id, task}` | `{}` |
| `crew_dry_run` | `{crewmate, replay? \| replay_ref?, policy?, triggers?, events?, origin?, prompt?}` | the report of a [dry run](#dry-run-replay-and-the-scenario-suite): `{report, id, crewmate, engine, replay, overlay, spent, recorded_usage, steps, summary}`; coded `crew.dry_run.invalid {field, reason}`, `crew.replay.newer {version, max}`; refused to a crewmate's own process. Cap `crew_dry_run`, Mobile scope `read` |
| `crew_replays` | `{crewmate}` | `{recording: {enabled, keep}, replays: [{ref, file, bytes, modified}]}`, names and sizes only. Cap `crew_dry_run`, Mobile scope `read` |
| `crewmate_recording_set` | `{id, enabled, keep?}` | `{recording: {enabled, keep}}`; turns the recording of the crewmate's turns on or off, audited as `config_changed {field: "recording"}`. Cap `crew_dry_run`, not on mobile |
| `crewmate_budget_raise` | `{id, command_id?}` | `{raised: [{limit, from, to}]}`; "raise for today" with no card, see [Budgets](#budgets). Cap `crew_budget`, Mobile scope `act` |
| `crew_value` | `{since, until?, scope?, id?, lookup?}` | the value report of a window; see [Digests and the value report](#digests-and-the-value-report). Cap `crew_value`, Mobile scope `read` |
| `crew_digest_get`, `crew_digest_set`, `crew_digest_list` | `{}`, `{digests?, lookup?}`, `{limit?, before?}` | the digest configuration, the same after a change (owner only, not from a phone), the digests that were made. Cap `crew_value`, Mobile scope `read` for `get` and `list` |
| `crew_attention` | `{}` | `{entries:[{id, kind, crewmate_id, crewmate_name, task_id, since, age_s, answer, …}]}`, oldest first; see [Run events and what needs you](#run-events-and-what-needs-you). Cap `crew_run_events`, Mobile scope `read` |
| `crew_run_since` | `{id, task, seq?, limit?}` | `{events, last_seq, more, truncated}`: the `crew_run` events after `seq`, at most 500. Cap `crew_run_events`, Mobile scope `read` |
| `crew_text_since` | `{id, task, message?, offset?}` | `{messages: [{message_id, start, text, ended, truncated}], settled, more}`: what hostd holds of a running task's reply from a message and the characters of it the client has, at most 64 KiB; see [The reply as it is written, and catching up](#the-reply-as-it-is-written-and-catching-up). Cap `crew_stream`, Mobile scope `read` |
| `crew_sync` | `{since?, watch?, limit?}` | `{state: "unchanged" \| "delta" \| "snapshot", cursor, …}`: what changed after a cursor; see the same section. Cap `crew_sync`, Mobile scope `read` |
| `crew_agui_engine_get` | `{id}` | `{configured, url, host, auth: {header, scheme, secret}, tools, max_history_bytes, state_bytes, idle_secs, status: {at, ok, code, message?}}`; the credential's name, never its value. See [AG-UI](#ag-ui). Cap `agui`, Mobile scope `read` |
| `crew_agui_engine_set` | `{id, url, auth?, tools?, max_history_bytes?, state_bytes?, idle_secs?}` | the same as `crew_agui_engine_get`; owner only (refused to a crewmate's own agent). Cap `agui`, not available on Mobile |
| `crew_agui_get` | `{}` | `{listener: {enabled, bind, port, cors_origins, running, addr?, error?}, tokens: [{id, name, prefix, scopes, crewmates, trusted, created_at, expires_at?, last_used?, revoked}]}`. Cap `agui`, Mobile scope `read` |
| `crew_agui_set` | `{enabled?, bind?, port?, cors_origins?}` | the same as `crew_agui_get`. Cap `agui`, not available on Mobile |
| `crew_agui_token_create` | `{name, scopes, crewmates, trusted?, expires_in_days?}` | `{token, secret}`; the secret is shown once. Owner's computer only. Cap `agui`, not available on Mobile |
| `crew_agui_token_revoke` | `{id}` | `{revoked}`; its open streams end at once. Cap `agui`, Mobile scope `act` |
| `push_wants` | `{caps}` | `{caps}`: the pushes this connection wants besides what every client gets (`crew_run_events`); every hostd. Mobile scope `read` |
| `crewmate_answer` | `{id, ask_id, key?, text?}` | answer an `ask_user` question |
| `crewmate_action_answer` | `{id, task, value, attachments?}` | answer a waiting action: a secret, text, a choice, `add`/`skip`, `override`/`retry` for a refusal, `happened`/`not_happened` for an `uncertain_call` card; `attachments` (up to 4 images, like a task's) only with `retry` on a `refused` or `prove_ui` card |
| `crewmate_memory`, `crewmate_memory_set` | `{id}`, `{id, text}` | `{text}`, `{}` (64 KiB max) |
| `knowledge_list` | `{scope?, status?, limit?}` | `{records, counts:{pending, active, retracted}, policy:{write, ttl_days, error?}, scopes:[{scope, kind, label}]}`; pending first, then newest; cap `crew_knowledge`; Mobile scope `read`; see [Organization memory](#organization-memory) |
| `knowledge_add`, `knowledge_update`, `knowledge_decide`, `knowledge_policy_set` | `{scope, text, confidence?, expires?}`, `{id, text?, confidence?, expires?}`, `{id, action}` (`approve`, `retract`, `restore`, `delete`), `{write?, ttl_days?}` | the record, the record, the record (`{}` for `delete`), the policy; coded `crew.knowledge.not_found`, `crew.knowledge.full`, `crew.knowledge.forbidden`; push `{"ev":"knowledge_changed","scope"?,"id"?}` (Mobile scope `read`); Mobile scope `act` |
| `crewmate_routine_set` | `{id, routines}` | `{}`; legacy: each routine is added as a schedule automation, or updates the one with its id, invalid cron rejected |
| `crewmate_triggers_set` | `{id, triggers[]}` | `{}`; see [Automations](#automations) |
| `crewmate_secret_set` | `{id, key, value}` | `{}` |
| `crewmate_usage` | `{id?, since?}` | usage records |
| `crewmate_audit` | `{id, since?, limit?, kind?}` | `{entries:[…]}` newest first, default 200; `since` unix seconds. Mobile scope `read` |
| `crew_audit` | `{since?, limit?, kind?}` | the crew-wide log, same shape |
| `crew_audit_verify` | `{id?, archives?}` | cap `crew_audit_chain`. `{logs:[{log, name, report}], isolated, keys_exposed}`; `report` has `status` (`ok`, `partial`, `broken`, `empty`), `lines`, `first_seq`, `last_seq`, `complete_from_start`, `segments`, `breaks`, `head`. No `id`: the crew log, the phones' and every crewmate's. Mobile scope `read`; an agent's own connection gets `crew.audit.forbidden` |
| `crew_audit_head` | `{logs?, pins?, all?}` | cap `crew_audit_chain`. `{heads:[{log, seq, hash, ts, key_id, sig}], pins:[{log, seq, status, proof}]}`: each head signed (`atlas-audit-head`; `all` takes every log's head in one call), and for each pin `{log, seq, hash}` the client remembered (at most 64, 8 of a log) the server's `status` (`ok`, `changed`, `shorter`, `aged_out`, `too_long` or `no_log`: only for a log id it does not know) and `proof` (`{lines, truncated}`: the raw lines from the pinned `seq`, at most 400 lines / 256 KiB, `null` when the log has not moved; `truncated` means more follows: ask again with the page's last line as the pin). A client decides from `proof`, not from `status`. Mobile scope `read` |
| `crew_audit_accept` | `{log, seq, hash, new_seq, new_hash}` or `{key_id}` | cap `crew_audit_chain`. The owner accepted a history that no longer matched their pin (the head must be a line of that log) or the signing key (it must be the current one): writes `audit_history_accepted` or `audit_key_accepted` (who, what) into the crew log; at most 10 a minute. A crewmate origin is refused (`crew.audit.forbidden`). Mobile scope `act` |
| `crew_audit_key` | `{}` | cap `crew_audit_chain`. `{key_id, public, created_at, retired, keys_exposed}`: the public half only. Mobile scope `read` |
| `crew_telegram_status`, `crew_telegram_set`, `crew_telegram_link` | `{}`, `{token?}`, `{}` | `{configured, chats}`, `{}`, `{code}` (desktop only; the token is never returned) |
| `crew_toolchain_status` | `{}` | `{isolated, rustup_home, proxies, toolchains:[{name, components}], projects:[{file, channel, components, targets, missing:{toolchain, components, targets}, met, fix}]}`; `isolated: false` on a server without per-crewmate users; Mobile scope `read` |
| `crew_toolchain_record` | `{channel, components?, targets?}` | `{}`; audits `toolchain_synced`, owner only (what `atlas crew toolchain sync` calls through `atlas hostd --crew-toolchain-record`); refused on a phone |
| `crew_voice_status` | `{}` | `{enabled, engine:{kind, label, model, ready, detail}\|null, max_seconds, audio, languages, replacements}`; Mobile scope `read` |
| `crew_voice_set` | `{enabled?, engine?, replacements?}` | the same as `crew_voice_status`; owner only (`crew.voice.forbidden`), refused for phones. See [Dictation](#dictation) |
| `crewmate_voice_put` | `{upload, piece_b64, last?}` | `{upload, bytes}`; `upload: ""` opens one (the id is hostd's), pieces of at most 512 KiB of a 16 kHz mono PCM WAV; refused for phones. Failures `crew.voice.too_long`, `crew.voice.bad_audio` |
| `crewmate_transcribe` | `{id, upload, language?, partial?}` | `{text, raw, engine:{kind, label}, language, duration_ms, partial}`; failures `crew.voice.off`, `crew.voice.not_installed`, `crew.voice.engine_failed` |
| `crew_settings_get`, `crew_settings_set` | `{short_replies, short_replies_model?}` | crew settings |
| `crew_engine_status`, `crew_engine_login` | `{refresh?}`, `{engine}` | `{engines:[{engine, state, reason?}]}` with `state` `signed_in` / `needs_signin` / `not_installed` / `unknown`; `{engine, pty}` (a terminal that runs only that engine's login; `unknown engine` for any name off the allowlist). Mobile scope `read` / `act`; the login is never relayed. Push `{"ev":"crew_engine_auth","engine","state","crewmate"}` (Mobile scope `read`). See [Signing in from the phone](#signing-in-from-the-phone) |
| `crew_github_status`, `_login_start`, `_login_poll`, `_logout`, `_connect_resume` | `{}` | see [GitHub](#github) |
| `push_register`, `push_unregister` | `{token, platform:"fcm", grant}`, `{token}` | `{}`; `grant` is what the relay issued for the token (optional on the wire for apps older than relay auth, which are then not notified) |
| `mobile_invite`, `mobile_invites`, `mobile_invite_dismiss` | `{url, name}`, `{}`, `{url}` | desktop-only invites to phones (TTL 120 s) |
| `crew_servers`, `crew_call`, `crew_event` | `{}`, `{server, cmd, args}`, push | phone to crew server relay |

### Crewmate object

```json
{
  "id": "a1b2c3d4",
  "name": "Reviewer",
  "role": "Review PRs and leave inline comments.",
  "agent": "claude",
  "approval": "ask",
  "mode": "ask",
  "state": "idle",
  "queued": 0,
  "running_task": { "id": "e5f6a7b8", "pane": "crew:a1b2c3d4:e5f6a7b8" },
  "last": { "text": "Done. Left 3 comments.", "state": "done", "ts": 1729612800 },
  "pending_approval": { "req": "r1", "tool_name": "Bash", "tool_input": {}, "pane_key": "crew:a1b2c3d4:e5f6a7b8" },
  "triggers": [
    {
      "id": "t1", "kind": { "type": "schedule", "cron": "0 9 * * 1-5" },
      "enabled": true, "prompt": "Review the open PRs and summarize.",
      "tz": "America/Sao_Paulo", "last_fired": 1729612800, "next_fire": 1729699200
    }
  ]
}
```

- `state`: `idle`, `working` (a task is running) or `needs_you` (a tool approval is pending, or a task is parked on a card).
- `running_task` exists only while a task runs; `pane` is the key to attach a terminal.
- `last`: the most recent task's result, error or prompt (first 140 characters), final state and time.
- `pending_approval` exists only in `needs_you`; a task parked on any card (`waiting_task`) is `needs_you` too, though its runner is still held, so `running_task` is present there and Stop works. A server before this (1.5.0-alpha.26 and earlier) said `working`; the desktop corrects that where the reply still shows the card.
- `waiting_task` (absent unless a task is parked on a card): `{id, action, result, attachments}`, the card the task is on (the one the runner holds, else the newest parked one) and the images the agent took for it (only the agent's, as records). Atlas Mobile's Captain's call lists a crewmate with a `refused` or `prove_ui` card from it, with Retry and Override in place. Its presence makes `state` `needs_you`, whatever the kind of card.
- `spoken_replies` (bool, always present): the agent is asked to end its replies with a `spoken:` line.
- `group` (string, only for a member of a group): the id of its crew group ([Groups](#groups)). Absent in the default group and on a server before groups.
- `triggers` is always present; `next_fire` is computed by the server.

### Task object

```json
{
  "id": "e5f6a7b8",
  "ts": 1729612800,
  "source": "mobile",
  "prompt": "Review the open PRs.",
  "state": "done",
  "pane": "crew:a1b2c3d4:e5f6a7b8",
  "result": "Left 3 comments on #42.",
  "error": null,
  "started_at": 1729612801,
  "finished_at": 1729612900,
  "steps": [{ "ts": 1729612820, "text": "Reading PR diff…" }]
}
```

- `source`: `mobile`, `desktop`, `telegram` or `trigger` (`routine` on tasks written before routines became automations).
- `error_code` (absent unless set): the stable name of `error` when hostd ended the task itself: `crew.budget.wall_time` (the limit it ran under is `run.budget.wall_minutes`) or `crew.budget.stopped` ([Budgets](#budgets)); clients word it in their own language.
- `outcome` (absent unless set): `quiet`, a `done` task of an automation with `quiet_ok` whose agent had nothing to report; nobody was notified ([One gate in front of every start](#one-gate-in-front-of-every-start)).
- `state`: `queued`, `running`, `waiting_action`, `done`, `failed` or `cancelled`.
- `steps` may be empty; `started_at` and `finished_at` are absent until reached. Other optional fields: `reply`, `reply_full`, `summarized`, `title`, `preparing`, `ask`, `action`, `answer`, `usage` (the sum of the task's turns), `waited_s` and `waiting_since` (seconds the task waited for a person, and since when it has been waiting; [Digests and the value report](#digests-and-the-value-report)), `trigger_id`, `tz`, `resumed` (a restart interrupted it and it started again) and `restarts` (how many).
- `attachments` (absent without images): the images sent with the prompt, `[{name, mime, bytes_len, sha256, path, source?}]`. `name` is one safe file name unique within the task, `mime` comes from the file's own bytes, `path` is where the agent finds it in its work dir (`.atlas/attachments/<task id>/<name>`). The bytes are never part of a task: fetch them with `crewmate_attachment`. See [Images on tasks](#images-on-tasks). `source` is `"agent"` for a capture the crewmate took and absent for what you sent.
- `spoken` (string, always present, `""` until the task finishes or when there is nothing to read): what a client reads aloud ([Spoken replies](#spoken-replies)).
- `ui` (absent unless true): the task is a [UI task](#ui-tasks-and-proof).
- `run` (absent while empty): the run record, see [What a task record holds](#what-a-task-record-holds).
