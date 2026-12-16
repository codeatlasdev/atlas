//! The crew spawn helper: how hostd, which stays the unprivileged `atlas-crew` user under
//! `NoNewPrivileges`, starts each crewmate as its own Linux user (`atlas-cm-<slug>`). Issue #200.
//!
//! A small root process (`atlas crew-spawn`, socket-activated by `atlas-crew-spawn.socket`) is the
//! only thing that can change uid. hostd asks it over a unix socket; the helper forks, drops to the
//! crewmate's user and execs an allowed engine binary, then hands the pty master back over
//! `SCM_RIGHTS` (the same mechanism as the live-upgrade handoff). hostd keeps the master and never
//! gains a privilege.
//!
//! | module     | what it owns                                                            |
//! |------------|-------------------------------------------------------------------------|
//! | `protocol` | request/reply types, the message size cap                                |
//! | `validate` | the pure rules every request must pass (user, binary, cwd, env, signal)  |
//! | `layout`   | where a crewmate's files live under isolation, and when isolation is on  |
//! | `wire`     | length-prefixed JSON framing with fds                                    |
//! | `cgroup`   | the per-crewmate memory cap: leaf cgroups, `memory.max`, OOM detection    |
//! | `exec`     | fork, drop to the crewmate's user, exec, return the pty master           |
//! | `git`      | run git as a crewmate in its own tree (hostd never runs git there itself)  |
//! | `peer`     | who is on the other end of the socket (`SO_PEERCRED`)                    |
//! | `peer_task`| which task holds a hook connection: its process descends from that task's agent (#951) |
//! | `server`   | the helper's loop: sessions, signals, exit codes, `atlas crew-spawn`     |
//! | `client`   | hostd's side: ask the helper, get the master back                        |
//! | `provision`| the second root service: create/remove a crewmate's user, egress rules   |
//! | `containers`| the containers helper (own unit): the crewmates' rootless Docker daemons (#1003)  |
//! | `egress`   | what one crewmate may reach (policy `egress`), names resolved to addresses |
//! | `netns`    | a network namespace per crewmate: addresses, rules, DNS, descriptors      |
//!
//! Everything that touches fds, sockets or users is Unix only; `protocol`, `validate` and `layout`
//! are plain data and compile everywhere (the CLI builds the install scripts from them on any OS).

pub mod cgroup;
#[cfg(unix)]
pub mod client;
#[cfg(unix)]
pub mod containers;
pub mod egress;
#[cfg(unix)]
pub mod exec;
#[cfg(unix)]
pub mod git;
#[cfg(unix)]
pub mod heavy;
pub mod layout;
pub mod limits;
#[cfg(unix)]
pub mod netns;
#[cfg(unix)]
pub mod peer;
#[cfg(unix)]
pub mod peer_task;
pub mod protocol;
#[cfg(unix)]
pub mod provision;
#[cfg(unix)]
pub mod readfile;
#[cfg(target_os = "linux")]
pub mod sandbox;
#[cfg(unix)]
pub mod server;
#[cfg(all(test, unix))]
pub(crate) mod testing;
pub mod validate;
#[cfg(unix)]
pub mod wire;
