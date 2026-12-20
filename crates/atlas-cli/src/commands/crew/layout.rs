//! Where a crew server keeps things, and how a server installed as "Atlas Bot" is moved to the new
//! names. Pure functions: what the host looked like goes in as a [`Probe`], the commands to run come
//! out of [`plan`], so every case is tested without ssh.

use atlas_core::crew::{LEGACY_USER, USER};

use crate::commands::deploy::remote::shq;

/// Binary dir. The old `/usr/local/lib/atlas-bot` is removed by the migration.
pub const INSTALL_DIR: &str = "/usr/local/lib/atlas-crew";
const LEGACY_INSTALL_DIR: &str = "/usr/local/lib/atlas-bot";
/// systemd unit name (without `.service`). The old one was `atlas-bot`.
pub const SERVICE: &str = "atlas-crew";
const LEGACY_SERVICE: &str = "atlas-bot";

/// What the host already has, asked over ssh before anything is changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Probe {
    /// `/etc/systemd/system/atlas-bot.service` exists (installed before the rename).
    pub legacy_unit: bool,
    /// The system user `atlas-bot` exists.
    pub legacy_user: bool,
    /// The system user `atlas-crew` exists.
    pub new_user: bool,
}

/// The system user a crew server runs as and its home (which holds `.atlas/`, the crewmates' data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    pub user: &'static str,
    pub home: String,
    /// The user has to be created (it does not exist yet).
    pub create: bool,
}

/// `atlas-crew` for a new install. A server that already has `atlas-bot` keeps it: its home holds
/// the data, and a system user is never renamed or deleted. When both exist the new one wins.
pub fn account(p: Probe) -> Account {
    let user = if p.legacy_user && !p.new_user {
        LEGACY_USER
    } else {
        USER
    };
    Account {
        user,
        home: format!("/var/lib/{user}"),
        create: !(p.new_user || p.legacy_user && user == LEGACY_USER),
    }
}

/// A line to tell the person installing that an existing user was reused.
pub fn reuse_notice(a: &Account) -> Option<String> {
    (a.user == LEGACY_USER).then(|| {
        atlas_i18n::t!(
            "cmd_crew_reuse_user",
            user = LEGACY_USER,
            home = a.home.as_str()
        )
    })
}

/// Shell to stop and remove the pre-rename service, in order. Empty when there is none.
/// Runs before the new unit is written: two units must never run one hostd twice.
pub fn retire_legacy_service(p: Probe) -> Vec<String> {
    if !p.legacy_unit {
        return vec![];
    }
    vec![
        format!("sudo systemctl stop {LEGACY_SERVICE} 2>/dev/null || true"),
        format!("sudo systemctl disable {LEGACY_SERVICE} 2>/dev/null || true"),
        format!("sudo rm -f /etc/systemd/system/{LEGACY_SERVICE}.service"),
        "sudo systemctl daemon-reload".to_string(),
    ]
}

/// The exit code of [`write_unit_script`] when a masked unit could not be unmasked.
pub const UNMASK_FAILED: i32 = 5;

/// Shell that writes the systemd unit `file` (stdin is its text), for every unit Atlas owns.
///
/// A masked unit is a symlink to `/dev/null`: `tee` through it loses the text and leaves the mask, and
/// `systemctl enable` then refuses the unit (issue #518). So the unit is unmasked first (and `unmasked:
/// <unit>` is printed, see [`unmasked_units`]), and the text goes to a temp file next to it that is
/// moved over the path: `mv` replaces whatever is at the path, a symlink to anywhere included, and never
/// writes through it. A failed unmask exits [`UNMASK_FAILED`], with nothing written.
pub fn write_unit_script(file: &str) -> String {
    let unit = file.rsplit('/').next().unwrap_or(file);
    let tmp = match file.rsplit_once('/') {
        Some((dir, _)) => format!("{dir}/.{unit}.atlas-new"),
        None => format!(".{unit}.atlas-new"),
    };
    let (file, tmp, unit) = (shq(file), shq(&tmp), shq(unit));
    format!(
        "case \"$(systemctl is-enabled {unit} 2>/dev/null)\" in masked*) \
sudo systemctl unmask {unit} >&2 || exit {UNMASK_FAILED}; echo unmasked: {unit};; esac; \
sudo tee {tmp} > /dev/null && sudo chmod 0644 {tmp} && sudo mv -f {tmp} {file}"
    )
}

/// The units [`write_unit_script`] had to unmask, read from its stdout (`unmasked: <unit>` lines).
pub fn unmasked_units(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter_map(|l| l.strip_prefix("unmasked: "))
        .map(str::trim)
        .collect()
}

/// The command that undoes a mask, for the person to run when Atlas could not.
pub fn unmask_command(unit: &str) -> String {
    format!("sudo systemctl unmask {unit}")
}

/// The `hint: <what to do>` stderr line printed right before the install fails (plain text, no ANSI):
/// Atlas Desktop shows the last `hint: ` line of a failed install as its "what to do" text.
pub fn unmask_hint(unit: &str) -> String {
    format!(
        "hint: run `{}` on the server, then retry",
        unmask_command(unit)
    )
}

/// What a failed [`write_unit_script`] (exit `code`, `stderr`) tells the person. One line, because the desktop
/// shows the last line of the install's output: a masked unit that could not be unmasked names the command to
/// run on the server; anything else carries the server's own message.
pub fn unit_write_error(code: i32, stderr: &str, file: &str) -> anyhow::Error {
    let unit = file.rsplit('/').next().unwrap_or(file);
    let no_reason = atlas_i18n::t!("cmd_crew_no_reason_given");
    let why = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or(&no_reason)
        .trim();
    if code == UNMASK_FAILED {
        anyhow::anyhow!(atlas_i18n::t!(
            "cmd_crew_unit_masked",
            unit = unit,
            why = why,
            command = unmask_command(unit)
        ))
    } else {
        anyhow::anyhow!(atlas_i18n::t!(
            "cmd_crew_unit_write_failed",
            unit = unit,
            why = why
        ))
    }
}

/// Shell to drop the old binary dir once the new binary is in place. Data is not under it.
pub fn remove_legacy_install_dir() -> String {
    format!("sudo rm -rf {LEGACY_INSTALL_DIR}")
}

/// Shell that prints the crew user of a host: `atlas-crew` unless only the pre-rename user exists.
/// The same rule as [`account`], for commands that only need the name (login, status, uninstall).
pub const WHICH_USER: &str = "if id atlas-crew >/dev/null 2>&1; then echo atlas-crew; elif id atlas-bot >/dev/null 2>&1; then echo atlas-bot; else echo atlas-crew; fi";

/// Shell that pauses (`true`) or resumes (`false`) every crewmate on a host: the hostd client runs as
/// the crew user in its data dir, the same daemon `status` reports. A failure is the caller's to see.
pub fn pause_script(pause: bool) -> String {
    let flag = if pause {
        "--crew-pause"
    } else {
        "--crew-resume"
    };
    format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd {flag} --dir \"/var/lib/$u/.atlas\""
    )
}

/// Shell that prints the value report of a crew server (`atlas hostd --crew-value`) as the crew user, in its data dir:
/// the running daemon answers when there is one, else the files are read. `since`, `scope` and `until` are checked by
/// the caller (letters, digits, `:`, `-`, `_`): they reach a shell.
pub fn value_script(since: &str, until: Option<u64>, scope: &str, no_lookup: bool) -> String {
    let until = until.map_or_else(String::new, |u| format!(" --until {u}"));
    let lookup = if no_lookup { " --no-lookup" } else { "" };
    format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd --crew-value --since {since} --scope {scope}{until}{lookup} --dir \"/var/lib/$u/.atlas\""
    )
}

/// Shell that turns a crewmate's containers on or off: the hostd client runs as the crew user and sends `crewmate_limits_set`
/// (the same request the desktop and the phone send), printing one JSON line. `crewmate` is an id or a name: letters, digits,
/// space, `.`, `_` and `-` only, so it is one quoted word to the shell; `None` for anything else.
pub fn containers_script(crewmate: &str, on: bool) -> Option<String> {
    let ok = !crewmate.is_empty()
        && crewmate.len() <= 64
        && crewmate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ' ' | '.' | '_' | '-'));
    ok.then(|| {
        format!(
            "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd --crew-containers '{crewmate}' {} --dir \"/var/lib/$u/.atlas\"",
            if on { "on" } else { "off" }
        )
    })
}

/// Shell that signs `agent` in as crewmate `id`: the hostd client runs as the crew user and asks hostd for the
/// engine's login terminal (`crew_engine_login`, the request the phone sends), which the spawn helper starts as the
/// crewmate under the same confinement as its agents. Never the engine as the crewmate over `sudo`: that runs
/// whatever the crewmate left in its own home (a hook, an MCP server) outside the sandbox, and anything it detaches
/// outlives the login and reads other crewmates' `/proc`. `None` for an `id` that is not a crewmate id or an unknown agent.
pub fn login_script(agent: &str, id: &str) -> Option<String> {
    atlas_host::crew::spawn::validate::user_for(id)?;
    let agent = atlas_core::agents::get(agent)?.id.as_str();
    Some(format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd --crew-login {agent} --login-as {id} --dir \"/var/lib/$u/.atlas\""
    ))
}

/// What `atlas crew login --account` does to the engine account it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountOp {
    /// Add the account when it is new, and sign it in (the engine's own login terminal).
    Login,
    /// Add an API key account; the key is read from stdin on the server, never an argument.
    ApiKey,
    /// Sign the account out and forget it.
    Remove,
}

/// Shell that works on the engine account `label` of `agent` through the running hostd (`atlas hostd --crew-login --account`,
/// the requests the phone sends): `op` says what. With `crewmate` it is that crewmate's own sign-in. The label is the
/// person's text, so it is single-quoted; `None` for an unknown agent, an id that is not a crewmate's, or a label that is
/// empty or holds a control character.
pub fn account_script(
    agent: &str,
    crewmate: Option<&str>,
    label: &str,
    op: AccountOp,
) -> Option<String> {
    if let Some(id) = crewmate {
        atlas_host::crew::spawn::validate::user_for(id)?;
    }
    let agent = atlas_core::agents::get(agent)?.id.as_str();
    if label.trim().is_empty() || label.chars().any(char::is_control) {
        return None;
    }
    let who = crewmate.map_or(String::new(), |id| format!(" --login-as {id}"));
    let op = match op {
        AccountOp::Login => "",
        AccountOp::ApiKey => " --account-key-stdin",
        AccountOp::Remove => " --account-remove",
    };
    Some(format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd --crew-login {agent}{who} --account {}{op} --dir \"/var/lib/$u/.atlas\"",
        atlas_core::ssh::shq(label.trim())
    ))
}

/// Shell that runs `atlas hostd --crew-secrets` as the crew user: the owner's list, revoke, restore and move of the
/// secrets (`atlas crew secrets`). Every argument is a plain id or name the caller already checked.
pub fn secrets_script(
    action: &str,
    owner: Option<&str>,
    name: Option<&str>,
    mode: Option<&str>,
    all: bool,
) -> String {
    let mut args = format!("--crew-secrets {action}");
    if let Some(o) = owner {
        args.push_str(&format!(" --secret-owner {o}"));
    }
    if let Some(n) = name {
        args.push_str(&format!(" --secret-name {n}"));
    }
    if let Some(m) = mode {
        args.push_str(&format!(" --secret-mode {m}"));
    }
    if all {
        args.push_str(" --secret-all");
    }
    format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd {args} --dir \"/var/lib/$u/.atlas\""
    )
}

/// The systemd units to query on a host: the current one, then the pre-rename one.
pub fn status_script() -> String {
    format!(
        "systemctl is-active {SERVICE}; systemctl status {SERVICE} --no-pager -l 2>&1 || true; \
         if [ -f /etc/systemd/system/{LEGACY_SERVICE}.service ]; then \
         echo '(pre-rename unit {LEGACY_SERVICE} is still installed: run atlas crew install to migrate)'; fi"
    )
}

/// `journalctl` for the crew service; `follow` streams.
pub fn logs_script(follow: bool) -> String {
    if follow {
        format!("journalctl -u {SERVICE} --no-pager -f")
    } else {
        format!("journalctl -u {SERVICE} -n 200 --no-pager")
    }
}

/// Shell that removes the crew service, binaries and user(s) from a host, both the current names
/// and the pre-rename ones. It first checks that no crew user is busy (an ssh session, a running task of
/// someone logged in as it; the unit's own hostd and its children do not count, stopping the unit ends
/// them) and, if one is, changes NOTHING and exits 1: `userdel` refuses a user with processes, and
/// finding that out after the unit and the binary are gone left a half-removed server. Uninstall never
/// kills processes on someone's server.
pub fn uninstall_script() -> String {
    let mut s = String::new();
    for user in [USER, LEGACY_USER] {
        let unit = if user == USER {
            SERVICE
        } else {
            LEGACY_SERVICE
        };
        s.push_str(&format!(
            "if id {user} >/dev/null 2>&1; then \
             main=$(systemctl show -p MainPID --value {unit} 2>/dev/null); \
             [ \"${{main:-0}}\" -gt 0 ] 2>/dev/null || main=; \
             own=\" $main $([ -n \"$main\" ] && pgrep -P \"$main\" 2>/dev/null | tr '\\n' ' ') \"; \
             for p in $(pgrep -u {user} 2>/dev/null); do \
             case \"$own\" in *\" $p \"*) ;; *) busy={user};; esac; done; \
             if [ -n \"$busy\" ]; then \
             echo \"{user} is still in use (an ssh session or a process runs as it): close Atlas Desktop and any ssh session as {user}, then run uninstall again. Nothing was removed.\" >&2; exit 1; fi; fi; "
        ));
    }
    for unit in [SERVICE, LEGACY_SERVICE] {
        s.push_str(&format!(
            "sudo systemctl stop {unit} 2>/dev/null || true; \
             sudo systemctl disable {unit} 2>/dev/null || true; \
             sudo rm -f /etc/systemd/system/{unit}.service; "
        ));
    }
    s.push_str("sudo systemctl daemon-reload 2>/dev/null || true; ");
    s.push_str(&format!("sudo rm -rf {INSTALL_DIR} {LEGACY_INSTALL_DIR}; "));
    for user in [USER, LEGACY_USER] {
        s.push_str(&format!(
            "if id {user} >/dev/null 2>&1; then sudo userdel -r {user} 2>/dev/null; fi; "
        ));
    }
    let still = [USER, LEGACY_USER]
        .map(|u| format!("id {u} >/dev/null 2>&1"))
        .join(" || ");
    s.push_str(&format!(
        "if {still}; then echo 'the crew user could not be removed (a process started as it after the check), then run uninstall again' >&2; exit 1; fi"
    ));
    s
}

/// The systemd unit text for a crew server running as `a`.
///
/// Hardening, all valid since systemd 245: the filesystem is read-only except the crew home
/// (`ProtectSystem=strict`, `ProtectHome=read-only`, `ReadWritePaths`; every agent dir on `PATH`
/// is inside that home), `MemoryMax=80%` and `TasksMax=4096` keep a runaway crewmate from taking
/// the host down, and the kernel tunables, cgroups and setuid bits are off limits.
pub fn systemd_unit(a: &Account) -> String {
    format!(
        "[Unit]\n\
Description=Atlas Crew (atlas hostd)\n\
After=network-online.target\n\
Wants=network-online.target\n\
[Service]\n\
User={user}\n\
Environment=ATLAS_HOSTD_IDLE_SECS=never\n\
Environment=ATLAS_CREW_HOST=1\n\
Environment=PATH={h}/.atlas/bin:{h}/.bun/bin:{h}/.local/bin:{h}/.opencode/bin:{h}/.npm-global/bin:/usr/local/bin:/usr/bin:/bin\n\
ExecStart={INSTALL_DIR}/atlas hostd\n\
Restart=always\n\
RestartSec=5\n\
NoNewPrivileges=true\n\
ProtectSystem=strict\n\
ProtectHome=read-only\n\
ReadWritePaths={h} -/var/lib/atlas-cm\n\
PrivateTmp=true\n\
ProtectKernelTunables=true\n\
ProtectControlGroups=true\n\
RestrictSUIDSGID=true\n\
MemoryMax=80%\n\
TasksMax=4096\n\
LimitNOFILE=65536\n\
[Install]\n\
WantedBy=multi-user.target\n",
        user = a.user,
        h = a.home
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(legacy_unit: bool, legacy_user: bool, new_user: bool) -> Probe {
        Probe {
            legacy_unit,
            legacy_user,
            new_user,
        }
    }

    // A fresh server gets the new names and a user to create.
    #[test]
    fn a_fresh_host_gets_atlas_crew_and_creates_the_user() {
        let a = account(probe(false, false, false));
        assert_eq!(a.user, "atlas-crew");
        assert_eq!(a.home, "/var/lib/atlas-crew");
        assert!(a.create);
        assert_eq!(reuse_notice(&a), None);
    }

    // Luan's servers run crewmates as atlas-bot: its home holds the data, so the install keeps the
    // user (never renames it) and says so.
    #[test]
    fn an_existing_atlas_bot_user_is_reused_never_recreated() {
        let a = account(probe(true, true, false));
        assert_eq!(a.user, "atlas-bot");
        assert_eq!(a.home, "/var/lib/atlas-bot");
        assert!(!a.create);
        assert!(reuse_notice(&a).unwrap().contains("atlas-bot"));
    }

    #[test]
    fn an_atlas_crew_user_already_there_is_kept_and_not_created_again() {
        let a = account(probe(false, false, true));
        assert_eq!((a.user, a.create), ("atlas-crew", false));
    }

    // Both users exist (a half-migrated host): the new one wins; atlas-bot is left alone.
    #[test]
    fn with_both_users_the_new_one_wins() {
        let a = account(probe(true, true, true));
        assert_eq!((a.user, a.create), ("atlas-crew", false));
        assert_eq!(reuse_notice(&a), None);
    }

    #[test]
    fn the_old_service_is_retired_in_order_before_anything_new_runs() {
        let steps = retire_legacy_service(probe(true, true, false));
        assert_eq!(steps.len(), 4);
        assert!(steps[0].contains("systemctl stop atlas-bot"));
        assert!(steps[1].contains("systemctl disable atlas-bot"));
        assert!(steps[2].contains("rm -f /etc/systemd/system/atlas-bot.service"));
        assert!(steps[3].contains("daemon-reload"));
    }

    #[test]
    fn no_old_service_means_nothing_to_retire() {
        assert!(retire_legacy_service(probe(false, true, false)).is_empty());
        assert!(retire_legacy_service(Probe::default()).is_empty());
    }

    #[test]
    fn the_unit_names_crew_runs_as_the_account_and_keeps_its_data_writable() {
        let fresh = systemd_unit(&account(probe(false, false, false)));
        assert!(fresh.contains("Description=Atlas Crew (atlas hostd)"));
        assert!(fresh.contains("User=atlas-crew"));
        assert!(fresh.contains("Environment=ATLAS_CREW_HOST=1"));
        assert!(fresh.contains("ExecStart=/usr/local/lib/atlas-crew/atlas hostd"));
        assert!(fresh.contains("ReadWritePaths=/var/lib/atlas-crew -/var/lib/atlas-cm\n"));
        assert!(fresh.contains("Environment=ATLAS_HOSTD_IDLE_SECS=never"));

        // The migrated server keeps its user and its home (the data), under the new unit.
        let old = systemd_unit(&account(probe(true, true, false)));
        assert!(old.contains("User=atlas-bot\n"));
        assert!(old.contains("ReadWritePaths=/var/lib/atlas-bot -/var/lib/atlas-cm\n"));
        assert!(old.contains("PATH=/var/lib/atlas-bot/.atlas/bin:"));
        assert!(old.contains("ExecStart=/usr/local/lib/atlas-crew/atlas hostd"));
        assert!(old.contains("ATLAS_CREW_HOST=1") && !old.contains("ATLAS_BOT_HOST"));
    }

    #[test]
    fn the_unit_is_valid_ini_with_the_agent_bins_on_path() {
        let unit = systemd_unit(&account(Probe::default()));
        for needle in [
            "[Unit]",
            "[Service]",
            "[Install]",
            "WantedBy=multi-user.target",
            "NoNewPrivileges=true",
            "ProtectSystem=strict",
            "PrivateTmp=true",
            ".bun/bin",
            ".local/bin",
            ".opencode/bin",
            ".npm-global/bin",
        ] {
            assert!(unit.contains(needle), "missing {needle}");
        }
    }

    // Crew review P0, PR #106 (no kill switch): pause/resume run the hostd client as the crew user, in its data
    // dir, so they reach the same daemon `status` shows (also for a server installed as atlas-bot).
    #[test]
    fn pause_and_resume_scripts_call_hostd_as_the_crew_user_in_its_dir() {
        let pause = pause_script(true);
        let resume = pause_script(false);
        for (sh, flag, other) in [
            (&pause, "--crew-pause", "--crew-resume"),
            (&resume, "--crew-resume", "--crew-pause"),
        ] {
            assert!(sh.contains(WHICH_USER), "{sh}");
            assert!(sh.contains("sudo -u \"$u\""), "{sh}");
            assert!(
                sh.contains("/usr/local/lib/atlas-crew/atlas hostd --crew-"),
                "{sh}"
            );
            assert!(sh.contains(flag) && !sh.contains(other), "{sh}");
            assert!(sh.contains("--dir \"/var/lib/$u/.atlas\""), "{sh}");
            // Unlike `status`, a failure must reach the caller: no `|| true`.
            assert!(!sh.contains("|| true"), "{sh}");
        }
    }

    // The value report runs as the crew user in its data dir, so it reaches the same daemon (or the same files) `status` shows.
    #[test]
    fn the_value_script_asks_hostd_as_the_crew_user_in_its_dir() {
        let sh = value_script("7d", Some(1_800_000_000), "group:abc", true);
        assert!(
            sh.contains(WHICH_USER) && sh.contains("sudo -u \"$u\""),
            "{sh}"
        );
        assert!(sh.contains("atlas hostd --crew-value --since 7d --scope group:abc --until 1800000000 --no-lookup"), "{sh}");
        assert!(sh.contains("--dir \"/var/lib/$u/.atlas\""), "{sh}");
        let plain = value_script("24h", None, "crew", false);
        assert!(
            !plain.contains("--until") && !plain.contains("--no-lookup"),
            "{plain}"
        );
        assert!(
            !plain.contains("|| true"),
            "a failure must reach the caller: {plain}"
        );
    }

    // Security review 4, C2: `atlas crew login --crewmate` ran `sudo -u atlas-cm-X sh -c '<engine>'` over ssh, the
    // engine in the host's mount namespace with the crewmate's own config (hooks, MCP servers) and no `ProtectProc`,
    // `no_new_privs` or memory cap, and a process it detached outlived the login and read other crewmates' /proc.
    // The sign-in is now the request the phone sends, so hostd's helper starts it like any agent.
    #[test]
    fn a_crewmates_sign_in_is_hostds_login_request_and_never_the_engine_run_as_the_crewmate_over_sudo()
     {
        let id = "3f2a9c1e-5b7d-4e8f-9a0b-1c2d3e4f5a6b";
        let sh = login_script("claude", id).unwrap();
        assert!(sh.contains(WHICH_USER), "{sh}");
        assert!(
            sh.contains(&format!(
                "sudo -u \"$u\" /usr/local/lib/atlas-crew/atlas hostd --crew-login claude --login-as {id} --dir \"/var/lib/$u/.atlas\""
            )),
            "{sh}"
        );
        // Nothing here becomes the crewmate's user or runs a shell of the crewmate's own.
        assert!(!sh.contains("atlas-cm-") && !sh.contains("sh -c"), "{sh}");
        // The injection guard: neither the id nor the agent carries shell, and an unknown agent is refused.
        assert!(login_script("claude", "x; id").is_none());
        assert!(login_script("claude", &format!("{id}; id")).is_none());
        assert!(login_script("claude; id", id).is_none());
        assert!(login_script("sh", id).is_none());
    }

    // An account's label is a person's text that goes into a shell on the server: quoted whole, so a label with a quote or
    // `$(...)` is data, and an empty one or a control character is refused before ssh runs anything.
    #[test]
    fn an_account_label_reaches_the_server_as_one_quoted_word() {
        let sh = account_script("claude", None, "it's $(id) Work", AccountOp::Login).unwrap();
        assert!(
            sh.contains(r#"--account 'it'\''s $(id) Work' --dir"#),
            "{sh}"
        );
        assert!(!sh.contains("--login-as"), "{sh}");
        let sh = account_script("codex", None, "Key 1", AccountOp::ApiKey).unwrap();
        assert!(
            sh.contains("--account 'Key 1' --account-key-stdin --dir"),
            "{sh}"
        );
        let sh = account_script("claude", None, "Old", AccountOp::Remove).unwrap();
        assert!(sh.contains("--account-remove"), "{sh}");
        assert!(account_script("claude", None, "  ", AccountOp::Login).is_none());
        assert!(account_script("claude", None, "a\nb", AccountOp::Login).is_none());
        assert!(account_script("sh", None, "x", AccountOp::Login).is_none());
        assert!(account_script("claude", Some("x; id"), "x", AccountOp::Login).is_none());
    }

    // Crew review P0, PR #106 comment 6874910355: the unit only had NoNewPrivileges/ProtectSystem/PrivateTmp,
    // so a crewmate could read other users' homes, fork-bomb the host or eat all its memory. Every
    // directive here exists in systemd 245 (Ubuntu 20.04, the oldest server we install on): ProtectHome
    // 214, TasksMax 227, MemoryMax 231 (a percentage since 238), ProtectKernelTunables and
    // ProtectControlGroups 232, RestrictSUIDSGID 242.
    #[test]
    fn the_unit_confines_homes_memory_tasks_and_the_kernel() {
        for a in [account(Probe::default()), account(probe(true, true, false))] {
            let unit = systemd_unit(&a);
            for needle in [
                "ProtectHome=read-only\n",
                "MemoryMax=80%\n",
                "TasksMax=4096\n",
                // A flood of connections to the capture proxy's ports must find descriptors left for the rest of hostd.
                "LimitNOFILE=65536\n",
                "ProtectKernelTunables=true\n",
                "ProtectControlGroups=true\n",
                "RestrictSUIDSGID=true\n",
            ] {
                assert!(unit.contains(needle), "{}: missing {needle}", a.user);
            }
        }
    }

    // ProtectHome=read-only makes /home, /root and /run/user read-only; the crew home must stay
    // writable wherever it is, and every dir the agents install into (omp, claude, codex, opencode,
    // bun) is under it and on PATH, so nothing an agent needs falls outside ReadWritePaths.
    #[test]
    fn the_crew_home_stays_writable_and_holds_every_agent_dir() {
        let a = account(Probe::default());
        let unit = systemd_unit(&a);
        assert!(unit.contains(&format!("ReadWritePaths={} -/var/lib/atlas-cm\n", a.home)));
        let path = unit
            .lines()
            .find_map(|l| l.strip_prefix("Environment=PATH="))
            .unwrap();
        for dir in path.split(':').filter(|d| d.contains("/.")) {
            assert!(
                dir.starts_with(&format!("{}/", a.home)),
                "{dir} is outside the writable home {}",
                a.home
            );
        }
        for want in [
            ".atlas/bin",
            ".bun/bin",
            ".local/bin",
            ".opencode/bin",
            ".npm-global/bin",
        ] {
            assert!(path.contains(want), "{want} not on PATH");
        }
    }

    // A directive in [Service] only counts there: all hardening must sit before [Install].
    #[test]
    fn hardening_lives_in_the_service_section() {
        let unit = systemd_unit(&account(Probe::default()));
        let svc = unit.split("[Service]").nth(1).unwrap();
        let svc = svc.split("[Install]").next().unwrap();
        for d in [
            "ProtectHome=",
            "MemoryMax=",
            "TasksMax=",
            "RestrictSUIDSGID=",
        ] {
            assert!(svc.contains(d), "{d} is not in [Service]");
        }
    }

    // Uninstall must clean a server of either generation, and say so when a user is still in use.
    #[test]
    fn uninstall_removes_both_generations_of_everything() {
        let sh = uninstall_script();
        for needle in [
            "systemctl stop atlas-crew",
            "systemctl stop atlas-bot",
            "rm -f /etc/systemd/system/atlas-crew.service",
            "rm -f /etc/systemd/system/atlas-bot.service",
            "rm -rf /usr/local/lib/atlas-crew /usr/local/lib/atlas-bot",
            "userdel -r atlas-crew",
            "userdel -r atlas-bot",
            "exit 1",
        ] {
            assert!(sh.contains(needle), "missing {needle}: {sh}");
        }
        // The units are stopped before their files go, and the user goes only after the service.
        assert!(sh.find("stop atlas-crew") < sh.find("userdel"));
    }

    #[test]
    fn status_and_logs_target_the_crew_unit_and_flag_a_leftover_old_one() {
        assert!(status_script().contains("systemctl is-active atlas-crew"));
        assert!(status_script().contains("atlas crew install to migrate"));
        assert_eq!(logs_script(true), "journalctl -u atlas-crew --no-pager -f");
        assert_eq!(
            logs_script(false),
            "journalctl -u atlas-crew -n 200 --no-pager"
        );
    }

    // The same rule as `account`, in shell: the new user wins, the old one is used when it is all there is.
    #[test]
    fn which_user_prefers_the_new_user_and_falls_back_to_the_old_one() {
        let i_new = WHICH_USER.find("id atlas-crew").unwrap();
        let i_old = WHICH_USER.find("id atlas-bot").unwrap();
        assert!(i_new < i_old);
        assert!(WHICH_USER.ends_with("else echo atlas-crew; fi"));
    }
}
