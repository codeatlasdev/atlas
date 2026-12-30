//! `atlas crew toolchain sync|status <ssh-target>`: the Rust toolchain a repository pins, installed once for every
//! crewmate of a crew server (#990).
//!
//! A crewmate that is its own Linux user must not download a toolchain into its home (1.7 GB per crewmate, and a
//! pinned channel without `rustfmt` or `clippy` fails the gate anyway): the spawn helper points its `RUSTUP_HOME` at one
//! shared home, `/usr/local/lib/atlas-crew/rust/rustup` (`atlas_host::crew::spawn::layout::RUSTUP_HOME`), turns rustup's
//! auto-install off and gives it a `CARGO_HOME` of its own. This command fills that home:
//!
//! ```text
//! rust/cargo/bin/   rustup and its proxies (cargo, rustc, cargo-fmt, cargo-clippy, ...), on the helper's PATH
//! rust/rustup/      toolchains/<channel>-<host>/ with their components and targets
//! ```
//!
//! - **The pin** is a project's `rust-toolchain.toml` (a path, default the current folder) or `--channel`,
//!   `--component` and `--target` (what a parked task prints, so the owner needs no checkout). What the home already has
//!   is read first ([`atlas_host::crew::toolchain`], the same code hostd checks a task with), and `--dry-run` stops there.
//! - **Everything that downloads runs as the crew user.** Root creates the one folder (`install -d`), and nothing else:
//!   `rustup-init` is fetched over https and checked against a pinned sha256 before it runs, `rustup toolchain install`
//!   is the crew user's, and the result is made world-readable and writable by nobody but the crew user, so a crewmate
//!   (in no shared group) can run the toolchain and neither change it nor add to it.
//! - **Idempotent**: what is installed is kept, only what the pin lacks is added; the first channel installed becomes
//!   rustup's default (a project with no pin gets it).
//! - **Audited**: once something was installed, the running hostd is told (`atlas hostd --crew-toolchain-record`) and
//!   writes the crew audit line `toolchain_synced`.
//!
//! Node and bun are not here on purpose: each is one binary in `/usr/local/bin` (or `engines/`) that crewmates run
//! read-only from the helper's pinned directories, and neither downloads a second copy of itself from a project's pin.

use std::path::PathBuf;

use anyhow::{Result, bail};
use atlas_host::crew::toolchain::{self as rust, Installed, Missing, RustPin};
use atlas_i18n::t;
use clap::{Args, Subcommand};
use serde_json::json;

use crate::commands::AtlasCommand;
use atlas_deploy::remote::Output;

use super::browsers::TargetArgs;
use super::layout::{INSTALL_DIR, WHICH_USER};
use super::privileged::Priv;

/// The rustup that bootstraps the shared home, pinned: one version, one checksum per architecture (the `.sha256` files
/// of `static.rust-lang.org/rustup/archive/<version>/<triple>/`). A new rustup is a new pin here.
pub const RUSTUP_VERSION: &str = "1.29.3";
const RUSTUP_SHA256_X86_64: &str =
    "b1c8cb14e30889e7e2999e6b69e62d9e9b9ffc0f4df8180564d306d9680e6c55";
const RUSTUP_SHA256_AARCH64: &str =
    "9f608c142e0e38a78957d0661ba1dfaf0b6fb37184cfaa4b9a0aa57af6184282";
const RUSTUP_URL: &str = "https://static.rust-lang.org/rustup/archive";

#[derive(Debug, Args)]
pub struct ToolchainArgs {
    #[command(subcommand)]
    pub command: ToolchainCommands,
}

#[derive(Debug, Subcommand)]
pub enum ToolchainCommands {
    /// Install what a project's rust-toolchain.toml pins into the crew server's shared Rust home, once for every crewmate; sudo only for creating its folder
    Sync(SyncArgs),
    /// Say what the shared Rust home holds, and what a project's pin still lacks
    Status(StatusArgs),
}

/// What to install: a project folder, or the names themselves.
#[derive(Debug, Args)]
pub struct PinArgs {
    /// The project whose rust-toolchain.toml says what to install (default: the current folder)
    #[arg(value_name = "PROJECT", conflicts_with = "channel")]
    pub project: Option<PathBuf>,
    /// The channel to install (`1.100.0`, `stable`), instead of a project's file
    #[arg(long)]
    pub channel: Option<String>,
    /// A component of the channel (`rustfmt`, `clippy`, `rust-src`); repeat for more
    #[arg(long = "component", short = 'c', requires = "channel")]
    pub components: Vec<String>,
    /// A target whose standard library to install (`aarch64-apple-darwin`); repeat for more
    #[arg(long = "target", short = 't', requires = "channel")]
    pub targets: Vec<String>,
}

#[derive(Debug, Args)]
pub struct SyncArgs {
    #[command(flatten)]
    pub target: TargetArgs,
    #[command(flatten)]
    pub pin: PinArgs,
    /// Only say what is missing; change nothing on the server
    #[arg(long)]
    pub dry_run: bool,
    /// Print one JSON object (the pin, what was missing, what ran) instead of text
    #[arg(long)]
    pub json: bool,
}

#[derive(Debug, Args)]
pub struct StatusArgs {
    #[command(flatten)]
    pub target: TargetArgs,
    #[command(flatten)]
    pub pin: PinArgs,
    /// Print one JSON object instead of text
    #[arg(long)]
    pub json: bool,
}

impl AtlasCommand for ToolchainArgs {
    async fn run(self) -> Result<()> {
        match self.command {
            ToolchainCommands::Sync(a) => sync(a).await,
            ToolchainCommands::Status(a) => status(a).await,
        }
    }
}

/// The pin `args` name: the flags, else the project's file. `None` when nothing names one (a `status` of the bare
/// home); an unusable file is an error either way.
fn pin_of(args: &PinArgs) -> Result<Option<RustPin>> {
    if let Some(channel) = &args.channel {
        return RustPin::new(channel, &args.components, &args.targets)
            .map(Some)
            .map_err(|why| anyhow::anyhow!("{}", t!("cmd_crew_toolchain_bad_pin", reason = why)));
    }
    let dir = args.project.clone().unwrap_or_else(|| PathBuf::from("."));
    match RustPin::read(&dir) {
        Ok(Some((pin, _))) => Ok(Some(pin)),
        Ok(None) if args.project.is_none() => Ok(None),
        Ok(None) => bail!(
            "{}",
            t!(
                "cmd_crew_toolchain_no_pin",
                file = rust::FILE,
                dir = dir.display().to_string()
            )
        ),
        Err(why) => bail!("{}", t!("cmd_crew_toolchain_bad_pin", reason = why)),
    }
}

/// Shell prelude of every script: `u` is the crew user, `d` the shared Rust folder, `as` runs a command as the crew user.
fn prelude() -> String {
    format!(
        "u=$({WHICH_USER}); d={dir}; as() {{ sudo -u \"$u\" \"$@\"; }}; ",
        dir = atlas_host::crew::spawn::layout::RUST_DIR
    )
}

/// As root, the one thing here that is not the crew user's: the shared folder, owned by the crew user and readable by
/// every crewmate (it also creates `/usr/local/lib/atlas-crew` on a server that has none yet).
pub fn root_script() -> String {
    format!(
        "u=$({WHICH_USER}); d={dir}; sudo install -d -m 0755 -o \"$u\" -g \"$u\" \"$d\"",
        dir = atlas_host::crew::spawn::layout::RUST_DIR
    )
}

/// As the crew user: `rustup-init` of the pinned version, fetched over https only and checked against its pinned
/// sha256 before it is made executable, run with `--default-toolchain none` into the shared home. Skipped when the
/// home has a rustup already. A mismatch deletes the file and exits 1 with the checksum tool's own `FAILED` on stderr.
pub fn bootstrap_script() -> String {
    format!(
        "{p}as sh -c 'd=\"$1\"; \
         [ -x \"$d/cargo/bin/rustup\" ] && exit 0; \
         case \"$(uname -m)\" in x86_64) t=x86_64-unknown-linux-gnu; sum=\"$3\";; aarch64|arm64) t=aarch64-unknown-linux-gnu; sum=\"$4\";; *) echo \"unsupported architecture: $(uname -m)\" >&2; exit 2;; esac; \
         mkdir -p \"$d/tmp\" && cd \"$d/tmp\" && \
         curl -fsSL --proto \"=https\" --proto-redir \"=https\" --tlsv1.2 --retry 3 -o rustup-init \"{url}/$2/$t/rustup-init\" && \
         {{ echo \"$sum  rustup-init\" | sha256sum -c - >&2 || {{ rm -f rustup-init; exit 1; }}; }} && \
         chmod 0755 rustup-init && \
         RUSTUP_HOME=\"$d/rustup\" CARGO_HOME=\"$d/cargo\" ./rustup-init -y --no-modify-path --profile minimal --default-toolchain none >&2 && \
         cd \"$d\" && rm -rf \"$d/tmp\"' _ \"$d\" '{version}' '{x86}' '{arm}'",
        p = prelude(),
        url = RUSTUP_URL,
        version = RUSTUP_VERSION,
        x86 = RUSTUP_SHA256_X86_64,
        arm = RUSTUP_SHA256_AARCH64,
    )
}

/// As the crew user: install `pin` into the shared home (a channel already there only gains what it lacks), and make
/// the first channel installed rustup's default. Every name was checked by [`RustPin::new`] (letters, digits and
/// `. _ + -`), so none can end a word of the script.
pub fn install_script(pin: &RustPin) -> String {
    let mut install = format!(
        "toolchain install {} --profile minimal --no-self-update",
        pin.channel
    );
    for c in &pin.components {
        install.push_str(&format!(" -c {c}"));
    }
    for tg in &pin.targets {
        install.push_str(&format!(" -t {tg}"));
    }
    format!(
        "{p}as env RUSTUP_HOME=\"$d/rustup\" CARGO_HOME=\"$d/cargo\" \"$d/cargo/bin/rustup\" {install} >&2 && \
         as sh -c 'grep -q default_toolchain \"$1/rustup/settings.toml\" 2>/dev/null || \
         RUSTUP_HOME=\"$1/rustup\" CARGO_HOME=\"$1/cargo\" \"$1/cargo/bin/rustup\" default \"$2\" >&2' _ \"$d\" '{channel}'",
        p = prelude(),
        channel = pin.channel,
    )
}

/// As the crew user: readable and runnable by everyone, writable by nobody but the crew user. The crewmates are other
/// users in no shared group, so `go-w` is what keeps them out of it.
pub fn lock_script() -> String {
    format!("{}as chmod -R a+rX,go-w \"$d\"", prelude())
}

/// What the shared folder holds, one fact per line: `rustup: yes|no`, `writable: <path>` for anything a user other
/// than the crew user could change, and `== <toolchain>` followed by that toolchain's `components` file. Reads only,
/// as the ssh user (everything is world-readable); always exits 0.
pub fn status_script() -> String {
    format!(
        "d={dir}; \
         if [ -x \"$d/cargo/bin/rustup\" ]; then echo 'rustup: yes'; else echo 'rustup: no'; fi; \
         bad=$(find \"$d\" ! -type l \\( -perm -g+w -o -perm -o+w \\) 2>/dev/null | head -n1); \
         [ -z \"$bad\" ] || echo \"writable: $bad\"; \
         for t in \"$d\"/rustup/toolchains/*; do [ -d \"$t\" ] || continue; echo \"== ${{t##*/}}\"; cat \"$t/lib/rustlib/components\" 2>/dev/null; done; \
         exit 0",
        dir = atlas_host::crew::spawn::layout::RUST_DIR
    )
}

/// What [`status_script`] printed.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Server {
    /// The shared home has a rustup.
    pub rustup: bool,
    /// A path a user other than the crew user could change: crewmates could alter their own toolchain.
    pub writable: Option<String>,
    pub toolchains: Vec<Installed>,
}

pub fn parse_status(out: &str) -> Server {
    let mut s = Server::default();
    let mut current: Option<(String, String)> = None;
    let flush = |cur: &mut Option<(String, String)>, s: &mut Server| {
        if let Some((name, listing)) = cur.take() {
            s.toolchains.push(Installed::from_listing(&name, &listing));
        }
    };
    for line in out.lines() {
        if let Some(name) = line.strip_prefix("== ") {
            flush(&mut current, &mut s);
            current = Some((name.trim().to_string(), String::new()));
        } else if let Some((_, listing)) = current.as_mut() {
            listing.push_str(line);
            listing.push('\n');
        } else if let Some(v) = line.strip_prefix("rustup: ") {
            s.rustup = v.trim() == "yes";
        } else if let Some(p) = line.strip_prefix("writable: ") {
            s.writable = Some(p.trim().to_string());
        }
    }
    flush(&mut current, &mut s);
    s
}

/// What to tell the running hostd after an install (`atlas hostd --crew-toolchain-record`), as the crew user in its
/// own data dir, like every client command of `atlas crew`. The names are checked, so the single quotes hold.
pub fn record_script(pin: &RustPin) -> String {
    let args = json!({
        "channel": pin.channel,
        "components": pin.components,
        "targets": pin.targets,
    });
    format!(
        "u=$({WHICH_USER}); sudo -u \"$u\" {INSTALL_DIR}/atlas hostd --crew-toolchain-record '{args}' --dir \"/var/lib/$u/.atlas\""
    )
}

/// What failed on the server, one message each.
enum Failed {
    Dir,
    Rustup,
    Checksum,
    Install,
    Lock,
}

fn fail(what: Failed, target: &str, o: &Output) -> anyhow::Error {
    let reason = if o.stderr.trim().is_empty() {
        o.stdout.trim()
    } else {
        o.stderr.trim()
    };
    // The last lines: rustup's progress is long and its end is where it says why.
    let reason: String = {
        let lines: Vec<&str> = reason.lines().collect();
        lines[lines.len().saturating_sub(6)..].join("\n")
    };
    let text = match what {
        Failed::Dir => t!(
            "cmd_crew_toolchain_fail_dir",
            target = target,
            reason = reason
        ),
        Failed::Rustup => t!(
            "cmd_crew_toolchain_fail_rustup",
            target = target,
            reason = reason
        ),
        Failed::Checksum => t!(
            "cmd_crew_toolchain_fail_checksum",
            target = target,
            reason = reason
        ),
        Failed::Install => t!(
            "cmd_crew_toolchain_fail_install",
            target = target,
            reason = reason
        ),
        Failed::Lock => t!(
            "cmd_crew_toolchain_fail_lock",
            target = target,
            reason = reason
        ),
    };
    anyhow::anyhow!("{text}")
}

/// The server's shared home, read over ssh as the ssh user.
async fn read_server(p: &Priv<'_>, target: &str) -> Result<Server> {
    let o = p.exec(&status_script()).await?;
    if o.code != 0 {
        if o.code == 255 {
            bail!(
                "{}",
                t!(
                    "cmd_crew_cannot_reach",
                    target = target,
                    reason = o.stderr.trim()
                )
            );
        }
        bail!("{}", t!("cmd_crew_check_failed", target = target));
    }
    Ok(parse_status(&o.stdout))
}

fn missing_json(m: &Missing) -> serde_json::Value {
    json!({"toolchain": m.toolchain, "components": m.components, "targets": m.targets})
}

/// What a pin lacks on `server`, in one sentence for a person. The channel is named, then each part by name.
fn lacks_line(pin: &RustPin, m: &Missing, target: &str) -> String {
    if m.toolchain {
        t!(
            "cmd_crew_toolchain_lacks_channel",
            channel = pin.channel.as_str(),
            target = target
        )
    } else {
        t!(
            "cmd_crew_toolchain_lacks_parts",
            channel = pin.channel.as_str(),
            parts = m.names().as_str(),
            target = target
        )
    }
}

async fn sync(a: SyncArgs) -> Result<()> {
    let Some(pin) = pin_of(&a.pin)? else {
        bail!(
            "{}",
            t!(
                "cmd_crew_toolchain_no_pin",
                file = rust::FILE,
                dir = ".".to_string()
            )
        );
    };
    let target = a.target.ssh_target.as_str();
    let r = a.target.remote();
    let step = |m: &str| {
        // A program reading `--json` reads stdout only; the steps are for the person watching.
        eprintln!(
            "  {} {m}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Live)
        );
    };
    // Reading needs no sudo: a dry run works for anyone who can ssh in.
    let reader = Priv::passwordless(&r);
    let before = read_server(&reader, target).await?;
    let missing = pin.missing(&before.toolchains);
    let needs_work = !missing.is_empty() || !before.rustup || before.writable.is_some();

    let report = |installed: bool, after: &Missing| {
        json!({
            "target": target,
            "pin": &pin,
            "missing": missing_json(&missing),
            "rustup": before.rustup,
            "dry_run": a.dry_run,
            "installed": installed,
            "ok": after.is_empty(),
        })
    };

    if !needs_work || a.dry_run {
        if a.json {
            println!(
                "{}",
                serde_json::to_string_pretty(&report(false, &missing))?
            );
        } else if !needs_work {
            println!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                t!(
                    "cmd_crew_toolchain_ready",
                    channel = pin.channel.as_str(),
                    target = target
                )
            );
        } else {
            println!("{}", lacks_line(&pin, &missing, target));
            if !before.rustup {
                println!(
                    "{}",
                    t!("cmd_crew_toolchain_would_rustup", version = RUSTUP_VERSION)
                );
            }
            println!("{}", t!("cmd_crew_toolchain_dry_run"));
        }
        return Ok(());
    }

    // Past the check, the steps change the server: sudo, like every install.
    let p = a.target.privileged(&r, "atlas crew toolchain sync").await?;
    step(&t!("cmd_crew_toolchain_step_dir"));
    let o = p.exec(&root_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::Dir, target, &o));
    }
    if !before.rustup {
        step(&t!(
            "cmd_crew_toolchain_step_rustup",
            version = RUSTUP_VERSION
        ));
        let o = p.exec(&bootstrap_script()).await?;
        if o.code != 0 {
            return Err(fail(
                if o.stderr.contains("FAILED") {
                    Failed::Checksum
                } else {
                    Failed::Rustup
                },
                target,
                &o,
            ));
        }
    }
    step(&t!(
        "cmd_crew_toolchain_step_install",
        channel = pin.channel.as_str()
    ));
    let o = p.exec(&install_script(&pin)).await?;
    if o.code != 0 {
        return Err(fail(Failed::Install, target, &o));
    }
    step(&t!("cmd_crew_toolchain_step_lock"));
    let o = p.exec(&lock_script()).await?;
    if o.code != 0 {
        return Err(fail(Failed::Lock, target, &o));
    }

    // Read it back: the pin is met, or the install did not do what it said.
    let after = read_server(&reader, target).await?;
    let still = pin.missing(&after.toolchains);
    if !still.is_empty() || after.writable.is_some() {
        bail!(
            "{}",
            t!(
                "cmd_crew_toolchain_not_met",
                lacks = lacks_line(&pin, &still, target)
            )
        );
    }

    step(&t!("cmd_crew_toolchain_step_record"));
    let recorded = p.exec(&record_script(&pin)).await?;
    if recorded.code != 0 {
        // The install happened; only its audit line did not (hostd is not running).
        eprintln!(
            "  {} {}",
            atlas_look::Out::stderr().mark(atlas_look::Mark::Needs),
            t!(
                "cmd_crew_toolchain_not_recorded",
                reason = recorded.stderr.trim()
            )
        );
    }
    if a.json {
        println!("{}", serde_json::to_string_pretty(&report(true, &still))?);
    } else {
        println!(
            "  {} {}",
            atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
            t!(
                "cmd_crew_toolchain_ready",
                channel = pin.channel.as_str(),
                target = target
            )
        );
    }
    Ok(())
}

async fn status(a: StatusArgs) -> Result<()> {
    let pin = pin_of(&a.pin)?;
    let target = a.target.ssh_target.as_str();
    let r = a.target.remote();
    let server = read_server(&Priv::passwordless(&r), target).await?;
    let missing = pin.as_ref().map(|p| p.missing(&server.toolchains));
    if a.json {
        let toolchains: Vec<_> = server
            .toolchains
            .iter()
            .map(|t| json!({"name": t.name, "components": t.components().collect::<Vec<_>>()}))
            .collect();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "target": target,
                "rustup": server.rustup,
                "writable": server.writable,
                "toolchains": toolchains,
                "pin": pin,
                "missing": missing.as_ref().map(missing_json),
            }))?
        );
    } else {
        if !server.rustup {
            println!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                t!("cmd_crew_toolchain_no_rustup", target = target)
            );
        }
        if let Some(path) = &server.writable {
            println!(
                "  {} {}",
                atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                t!("cmd_crew_toolchain_writable", path = path.as_str())
            );
        }
        for tc in &server.toolchains {
            println!("{}", tc.name);
        }
        if let (Some(pin), Some(m)) = (&pin, &missing) {
            if m.is_empty() {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Done),
                    t!(
                        "cmd_crew_toolchain_ready",
                        channel = pin.channel.as_str(),
                        target = target
                    )
                );
            } else {
                println!(
                    "  {} {}",
                    atlas_look::Out::stdout().mark(atlas_look::Mark::Failed),
                    lacks_line(pin, m, target)
                );
                println!(
                    "{}",
                    t!(
                        "cmd_crew_toolchain_fix",
                        command = pin.sync_command().replace("<ssh-target>", target).as_str()
                    )
                );
            }
        }
    }
    // Like `atlas crew browsers status`: a pin that is not met, or a home a crewmate could change, is a failure.
    if missing.as_ref().is_some_and(|m| !m.is_empty()) || server.writable.is_some() {
        std::process::exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn pin() -> RustPin {
        RustPin::new(
            "1.100.0",
            &["rustfmt".to_string(), "clippy".to_string()],
            &["aarch64-apple-darwin".to_string()],
        )
        .unwrap()
    }

    fn all_scripts() -> Vec<(&'static str, String)> {
        vec![
            ("root", root_script()),
            ("bootstrap", bootstrap_script()),
            ("install", install_script(&pin())),
            ("lock", lock_script()),
            ("status", status_script()),
            ("record", record_script(&pin())),
        ]
    }

    // Root creates one folder and nothing else; every download, install and permission change is the crew user's.
    // rustup is code from the network: it never runs as root.
    #[test]
    fn root_only_creates_the_folder_and_everything_else_is_the_crew_user() {
        assert!(
            root_script().contains("sudo install -d -m 0755"),
            "{}",
            root_script()
        );
        assert_eq!(root_script().matches("sudo ").count(), 1);
        for (name, s) in all_scripts() {
            if name == "root" || name == "status" {
                continue;
            }
            assert_eq!(
                s.matches("sudo ").count(),
                s.matches("sudo -u \"$u\" ").count(),
                "{name} has a sudo that is not the crew user's: {s}"
            );
        }
        // The status only reads.
        assert!(!status_script().contains("sudo"));
    }

    // The checksum is checked before the file is made executable or run, and never piped into a shell.
    #[test]
    fn rustup_init_is_verified_before_it_runs_and_never_piped_into_a_shell() {
        let s = bootstrap_script();
        let (curl, sum, chmod, run) = (
            s.find("curl ").unwrap(),
            s.find("sha256sum -c").unwrap(),
            s.find("chmod 0755").unwrap(),
            s.find("./rustup-init").unwrap(),
        );
        assert!(curl < sum && sum < chmod && chmod < run, "{s}");
        assert!(s.contains(RUSTUP_SHA256_X86_64) && s.contains(RUSTUP_SHA256_AARCH64));
        assert!(s.contains("--proto \"=https\"") && s.contains("--tlsv1.2"));
        assert!(s.contains("--no-modify-path") && s.contains("--default-toolchain none"));
        for (name, s) in all_scripts() {
            assert!(!s.contains("| sh ") && !s.contains("| bash"), "{name}");
            assert!(!s.contains('`') && !s.contains("eval "), "{name}");
        }
    }

    // Crewmates are other users in no shared group: group and other must not write, and everyone must read.
    #[test]
    fn the_home_is_left_readable_and_writable_by_the_crew_user_alone() {
        let s = lock_script();
        assert!(s.contains("chmod -R a+rX,go-w"), "{s}");
        assert!(status_script().contains("-perm -g+w -o -perm -o+w"));
    }

    // Every name of the pin is a word of its own in the script: nothing a flag carries can end it.
    #[test]
    fn the_install_names_every_part_of_the_pin_and_nothing_else() {
        let s = install_script(&pin());
        assert!(
            s.contains("toolchain install 1.100.0 --profile minimal --no-self-update -c rustfmt -c clippy -t aarch64-apple-darwin"),
            "{s}"
        );
        assert!(s.contains("RUSTUP_HOME=\"$d/rustup\"") && s.contains("CARGO_HOME=\"$d/cargo\""));
        // A name that is not one never gets here.
        for bad in ["1.100.0; rm -rf /", "a b", "$(x)", "", "x'y"] {
            assert!(RustPin::new(bad, &[], &[]).is_err(), "{bad:?}");
        }
        assert!(RustPin::new("1.100.0", &["clippy'; id".into()], &[]).is_err());
    }

    // What the status script prints for a home with two toolchains, one of them half installed.
    #[test]
    fn the_status_of_a_server_is_read_back_into_toolchains_and_findings() {
        let out = "rustup: yes\nwritable: /usr/local/lib/atlas-crew/rust/rustup/settings.toml\n== 1.100.0-x86_64-unknown-linux-gnu\ncargo-x86_64-unknown-linux-gnu\nrustfmt-preview-x86_64-unknown-linux-gnu\nrust-std-aarch64-apple-darwin\n== stable-x86_64-unknown-linux-gnu\n";
        let s = parse_status(out);
        assert!(s.rustup);
        assert_eq!(
            s.writable.as_deref(),
            Some("/usr/local/lib/atlas-crew/rust/rustup/settings.toml")
        );
        assert_eq!(s.toolchains.len(), 2);
        let m = pin().missing(&s.toolchains);
        assert!(!m.toolchain);
        assert_eq!(m.components, ["clippy"]);
        assert!(m.targets.is_empty());
        // Nothing installed yet: the whole pin is missing, and rustup is.
        let empty = parse_status("rustup: no\n");
        assert!(!empty.rustup && empty.toolchains.is_empty() && empty.writable.is_none());
        assert!(pin().missing(&empty.toolchains).toolchain);
    }

    // What hostd prints on a parked task is what this command takes: the same words, in the same flags.
    #[test]
    fn the_fix_command_hostd_prints_is_a_command_this_one_parses() {
        use clap::Parser;
        #[derive(Parser)]
        struct Cli {
            #[command(subcommand)]
            c: ToolchainCommands,
        }
        let line = pin().sync_command().replace("<ssh-target>", "me@srv");
        let words = line.split_whitespace().skip(3);
        let parsed = Cli::try_parse_from(std::iter::once("toolchain").chain(words)).unwrap();
        let ToolchainCommands::Sync(a) = parsed.c else {
            panic!("sync")
        };
        assert_eq!(a.target.ssh_target, "me@srv");
        assert_eq!(pin_of(&a.pin).unwrap().unwrap(), pin());
    }

    #[test]
    fn a_project_folder_and_the_flags_are_two_ways_to_the_same_pin() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("rust-toolchain.toml"),
            "[toolchain]\nchannel = \"1.100.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\ntargets = [\"aarch64-apple-darwin\"]\n",
        )
        .unwrap();
        let from_file = pin_of(&PinArgs {
            project: Some(tmp.path().to_path_buf()),
            channel: None,
            components: vec![],
            targets: vec![],
        })
        .unwrap()
        .unwrap();
        assert_eq!(from_file, pin());
        // A folder without the file is said, not guessed.
        let empty = tempfile::tempdir().unwrap();
        let e = pin_of(&PinArgs {
            project: Some(empty.path().to_path_buf()),
            channel: None,
            components: vec![],
            targets: vec![],
        })
        .unwrap_err()
        .to_string();
        assert!(e.contains("rust-toolchain.toml"), "{e}");
    }
}

/// The generated scripts run for real against a simulated crew server (`server_sim`): a fake `sudo`, `curl`, `uname`,
/// `find` is the real one, and a fake `rustup`. Nothing of the scripts is mocked.
#[cfg(all(test, unix))]
mod sim_tests {
    use super::super::server_sim::Sim;
    use super::tests::pin;
    use super::*;

    const RUST: &str = "lib/atlas-crew/rust";

    fn sim() -> Sim {
        let s = Sim::new();
        std::fs::create_dir_all(s.path("var/lib/atlas-crew")).unwrap();
        s.fake("uname", "[ \"$1\" = -m ] && echo x86_64 || echo Linux");
        s.fake("install", "while [ $# -gt 0 ]; do case \"$1\" in -d|-m|-o|-g) [ \"$1\" = -d ] || shift;; -*) ;; *) mkdir -p \"$1\";; esac; shift; done");
        for t in ["find", "grep", "sort", "basename"] {
            s.link_real(t);
        }
        s
    }

    /// A rustup that installs like the real one: a toolchain directory with a `components` file listing what was asked.
    fn fake_rustup(s: &Sim) {
        s.write(
            &format!("{RUST}/cargo/bin/rustup"),
            b"#!/bin/sh\n\
              echo \"rustup $*\" >> \"$ROOT/log/rustup\"\n\
              case \"$1\" in\n\
              toolchain) ch=$3; shift 3; comps=''\n\
                while [ $# -gt 0 ]; do case \"$1\" in -c) comps=\"$comps $2\"; shift;; -t) comps=\"$comps rust-std-$2\"; shift;; esac; shift; done\n\
                d=\"$RUSTUP_HOME/toolchains/$ch-x86_64-unknown-linux-gnu/lib/rustlib\"; mkdir -p \"$d\"\n\
                for c in cargo-x86_64-unknown-linux-gnu rustc-x86_64-unknown-linux-gnu $comps; do echo \"$c\" >> \"$d/components\"; done\n\
                sort -u \"$d/components\" > \"$d/c.tmp\"; mv \"$d/c.tmp\" \"$d/components\";;\n\
              default) echo \"default_toolchain = \\\"$2\\\"\" > \"$RUSTUP_HOME/settings.toml\";;\n\
              esac\n",
        );
    }

    // The real install script installs the pin into the shared folder, makes the first channel the default, and
    // the lock leaves nobody but the crew user able to write; the status script reads it back and finds the pin met.
    #[test]
    fn an_install_lands_in_the_shared_home_and_reads_back_as_met_and_locked() {
        let s = sim();
        fake_rustup(&s);
        let run = s.run(
            &format!("{} && {}", install_script(&pin()), lock_script()),
            b"",
        );
        assert_eq!(run.code, Some(0), "{}\n{}", run.stdout, run.stderr);
        let log = s.read("log/rustup");
        assert!(
            log.contains("toolchain install 1.100.0 --profile minimal --no-self-update -c rustfmt -c clippy -t aarch64-apple-darwin"),
            "{log}"
        );
        assert!(log.contains("default 1.100.0"), "{log}");
        assert!(
            s.read(&format!("{RUST}/rustup/settings.toml"))
                .contains("1.100.0")
        );

        let status = s.run(&status_script(), b"");
        assert_eq!(status.code, Some(0), "{}", status.stderr);
        let server = parse_status(&status.stdout);
        assert!(server.rustup, "{}", status.stdout);
        assert_eq!(server.writable, None, "locked: {}", status.stdout);
        assert!(pin().missing(&server.toolchains).is_empty());
    }

    // A second install of the same pin installs nothing new and does not move the default.
    #[test]
    fn a_default_is_set_once_and_the_status_names_a_path_another_user_could_write() {
        let s = sim();
        fake_rustup(&s);
        assert_eq!(s.run(&install_script(&pin()), b"").code, Some(0));
        let other = RustPin::new("1.99.0", &[], &[]).unwrap();
        assert_eq!(s.run(&install_script(&other), b"").code, Some(0));
        let log = s.read("log/rustup");
        assert_eq!(log.matches("default ").count(), 1, "{log}");
        assert!(!log.contains("default 1.99.0"), "{log}");

        // Before the lock, the files the crew user wrote are writable by their group on this machine's umask or not;
        // a world-writable one is always named.
        let f = s.path(&format!("{RUST}/rustup/settings.toml"));
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o666)).unwrap();
        }
        let server = parse_status(&s.run(&status_script(), b"").stdout);
        assert!(server.writable.is_some(), "{server:?}");
        assert_eq!(s.run(&lock_script(), b"").code, Some(0));
        assert_eq!(
            parse_status(&s.run(&status_script(), b"").stdout).writable,
            None
        );
    }

    // rustup-init is served wrong bytes: the pinned checksum fails, it is deleted, and nothing ran.
    #[test]
    fn a_rustup_init_that_fails_its_checksum_is_deleted_and_never_runs() {
        let s = sim();
        s.fake(
            "curl",
            "while [ $# -gt 0 ]; do case \"$1\" in -o) out=\"$2\"; shift;; --retry|--proto|--proto-redir) shift;; -*) ;; esac; shift; done\n\
             printf '#!/bin/sh\\necho ran >> \"$ROOT/log/ran\"\\n' > \"$out\"",
        );
        if !["/usr/bin/sha256sum", "/bin/sha256sum"]
            .iter()
            .any(|p| std::path::Path::new(p).exists())
        {
            s.fake("sha256sum", "exec shasum -a 256 \"$@\"");
        }
        let run = s.run(&bootstrap_script(), b"");
        assert_eq!(run.code, Some(1), "{}\n{}", run.stdout, run.stderr);
        assert!(run.stderr.contains("FAILED"), "{}", run.stderr);
        assert!(
            !s.exists(&format!("{RUST}/tmp/rustup-init")),
            "the bad file stayed"
        );
        assert!(
            !s.exists("log/ran"),
            "rustup-init ran without a matching checksum"
        );
        // The install tells a checksum from a network failure by that word.
        let o = Output {
            code: 1,
            stdout: run.stdout,
            stderr: run.stderr,
        };
        assert!(o.stderr.contains("FAILED"));
    }

    // A home that has a rustup is not downloaded again.
    #[test]
    fn a_home_with_a_rustup_is_not_bootstrapped_again() {
        let s = sim();
        fake_rustup(&s);
        s.fake("curl", "echo called >> \"$ROOT/log/curl\"; exit 22");
        let run = s.run(&bootstrap_script(), b"");
        assert_eq!(run.code, Some(0), "{}\n{}", run.stdout, run.stderr);
        assert!(!s.exists("log/curl"), "{}", s.read("log/curl"));
    }
}
