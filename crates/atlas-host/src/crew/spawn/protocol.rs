//! The wire types of the crew spawn helper: what hostd (user `atlas-crew`) may ask the root helper
//! for, and what comes back. Plain serde types, no I/O: [`super::validate`] decides which requests
//! are acceptable, [`super::wire`] frames them.
//!
//! One message is one length-prefixed JSON document (see `wire`); a spawn reply carries the
//! pty master (or one end of a socketpair) as `SCM_RIGHTS` ancillary data, never in the JSON.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Largest request or reply body the helper reads. A spawn request is a few hundred bytes; the
/// cap keeps a hostile or buggy peer from making a root process allocate.
pub const MAX_MESSAGE: usize = 64 * 1024;

/// How the child's stdio is wired.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// A pty: the reply carries the master, the child gets the slave as controlling terminal.
    Pty,
    /// One end of a `socketpair` as stdin/stdout, stderr merged: headless engines.
    Pipe,
}

/// Start `argv` as the crewmate's own user. Everything here is data: the helper never runs a shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnReq {
    /// The crewmate the child belongs to (a provisioned `atlas-cm-<slug>` user).
    pub user: String,
    /// `argv[0]` must be one of [`super::validate::is_engine_binary`], resolved by the helper in
    /// its own pinned directory, never from the request.
    pub argv: Vec<String>,
    /// Environment the child gets, on top of a fixed minimal one.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Working directory; must be inside `/var/lib/atlas-cm/<slug>/`.
    pub cwd: String,
    pub mode: Mode,
    #[serde(default = "default_cols")]
    pub cols: u16,
    #[serde(default = "default_rows")]
    pub rows: u16,
    /// The task this process works for (#951), when it is a task's agent: what the helper answers a
    /// [`Request::PeerTask`] with for a connection made by this process or any of its descendants. Absent from
    /// an older hostd, and for a spawn that is no task's (a sign-in terminal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
}

/// Run `git` as the crewmate, in its own tree, and answer with its output. hostd never runs git in a
/// crewmate's tree itself: the crewmate controls that tree's `.git/config` (`core.fsmonitor`, filters,
/// `core.sshCommand`, credential helpers), and any of them is code that runs as whoever runs git. As the
/// crewmate it is the crewmate's own code, which it could run anyway.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitReq {
    /// The crewmate whose tree it is (a provisioned `atlas-cm-<slug>` user).
    pub user: String,
    /// `git`'s arguments: `args[0]` is a subcommand of [`super::validate::GIT_SUBCOMMANDS`], never an
    /// option, so `-c` and `--exec-path` cannot come first. The helper adds its own fixed options.
    pub args: Vec<String>,
    /// Working directory; must be inside `/var/lib/atlas-cm/<slug>/`.
    pub cwd: String,
    /// A GitHub token for `github.com` over https (`gh auth token`), for the commands that talk to
    /// the network. It reaches git only as an environment variable of this one process.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    /// Seconds before the helper kills the process tree and answers `timed_out`.
    pub timeout_secs: u64,
}

/// Most a [`ReadReq`] returns; a longer file is refused, never cut.
pub const READ_MAX: u64 = 64 * 1024;

/// Read `path` as the crewmate `user`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadReq {
    /// The crewmate whose identity reads it (a provisioned `atlas-cm-<slug>` user).
    pub user: String,
    /// An absolute path, as the owner named it.
    pub path: String,
}

fn default_cols() -> u16 {
    120
}
fn default_rows() -> u16 {
    40
}

/// One request to the helper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Spawn(SpawnReq),
    /// Signal a session this helper started: its whole process group (every spawn is its own session,
    /// so that is the tree it started). `sig` is one of [`super::validate::SIGNALS`].
    Signal {
        session: u64,
        sig: i32,
    },
    /// Exit status of a session: `exited: false` while it runs, the code when it is known.
    Wait {
        session: u64,
    },
    /// Working directory of a session's process (replaces `lsof` across uids).
    Cwd {
        session: u64,
    },
    /// End every process of a crewmate's user (SIGKILL): what a session leaves behind when it
    /// daemonizes, and the one way hostd can reach another uid's processes. Used when a task ends
    /// or the crewmate is deleted.
    Reap {
        user: String,
    },
    /// End every process of one task of a crewmate (#1004, review N4): what its agent started, what that left behind with `setsid`
    /// or a double fork (every process of the task's cgroup, `cgroup::Pool::task_leaf`), and the gates it ran; and answer once
    /// none is left. hostd asks before any git of its own touches the task's tree, so nothing of the task can race it. The tasks
    /// of the crewmate beside it, and its other sessions, are not touched (`Reap` ends all of them).
    EndTask {
        user: String,
        task: String,
    },
    /// Set the memory cap of every agent (bytes; the `agent_memory_max` setting, or the computed
    /// default). The helper rewrites `memory.max` of the leaves that exist and uses it for new ones.
    SetMemoryCap {
        bytes: u64,
    },
    /// Give one crewmate's leaf a cap of its own (`bytes`), or back the common one (`None`): the
    /// crewmate's `memory_max`, else its group's `agent_memory_max` (#807). `source` says which, so an
    /// OOM kill can name the setting. The leaf that exists is rewritten, a new one starts with it.
    SetUserMemoryCap {
        user: String,
        #[serde(default)]
        bytes: Option<u64>,
        #[serde(default)]
        source: super::cgroup::CapSource,
    },
    /// Whether agents run under a memory cap, and which.
    MemoryCap,
    /// Give one crewmate's leaf its CPU and disk caps (#710); a field that is `None` is no cap, so a request always
    /// says the whole set and removing a cap is leaving it out. Answered with what the helper can apply here.
    SetUserLimits {
        user: String,
        #[serde(flatten)]
        limits: super::limits::Limits,
    },
    /// What the helper can apply (CPU, disk) on this machine.
    Controllers,
    /// The counters of a crewmate's leaf: CPU used and throttled, memory now and at its peak, memory kills, disk.
    LeafStats {
        user: String,
    },
    /// End a crewmate's heavy-queue holder that passed its limit: `pid` must be a process of `user` that holds the
    /// flock of `slot-<slot>.lock` in the crew's queue directory. The helper proves that itself; a pid it cannot prove is
    /// refused and nothing is signalled.
    EndHeavy {
        user: String,
        pid: u32,
        slot: u32,
    },
    /// Run git as a crewmate; the reply carries what it wrote to stdout as an fd.
    Git(GitReq),
    /// Start the crewmate's rootless container daemon (`dockerd-rootless.sh`) as the crewmate, **inside its network
    /// namespace** and its memory leaf, and answer once its socket (`<crewmate dir>/run/docker.sock`) exists. Idempotent: a
    /// daemon that is up is left alone. Nothing of the command comes from the request: the helper builds it. Refused on a
    /// server that does not run crewmates in namespaces (a container's published ports would be on the host's loopback).
    ContainersUp {
        user: String,
    },
    /// End the crewmate's container daemon and, with it, every container it started (they are in its own PID namespace).
    ContainersDown {
        user: String,
    },
    /// Read a file as the crewmate: what the crewmate's own user can read, at most [`READ_MAX`] bytes, a regular file only. The reply
    /// carries the bytes as an fd. For a file hostd must read but whose path the crewmate may have swapped for a link (the owner's
    /// `OPENCODE_CONFIG`): hostd (which reads every crewmate's sealed files) would follow the link, the crewmate's user cannot.
    ReadFile(ReadReq),
    /// The version of this helper: `atlas crew status` compares it with hostd's, because a helper that was not
    /// restarted after an update keeps running the old code (#693). It also lists what the helper can do
    /// ([`CAP_PEER_TASK`]): a request an older helper does not know closes the connection, so hostd asks first.
    Version,
    /// Which task of which crewmate holds the TCP connection `peer` (its client end, as the server sees it
    /// accept) made to `local` (the hook port) on loopback (#951). The answer is what the kernel says: the
    /// processes that hold the socket, and the live task each descends from. Never what the caller wrote.
    PeerTask {
        /// The crewmate's user (`atlas-cm-<slug>`) the request claims to be from: the helper reads only that crewmate's
        /// agents' network views and processes, so another crewmate's load or sockets never change the answer.
        user: String,
        peer: std::net::SocketAddr,
        local: std::net::SocketAddr,
    },
    /// The memory budget of every heavy job together (bytes; the `heavy_memory_max` setting, or the computed default,
    /// `cgroup::compute_heavy_cap`): the `memory.max` of the crew-wide heavy node, where the `gate` tool's
    /// `atlas run --heavy` runs outside the crewmate's own leaf. Answered with `MemoryCap` (the budget now).
    SetHeavyMemory {
        bytes: u64,
    },
}

/// What [`Response::Version`] lists when the helper answers [`Request::PeerTask`].
pub const CAP_PEER_TASK: &str = "peer_task";

/// What [`Response::Version`] lists when the helper confines the tasks that have a worktree of their own to writing it
/// ([`super::sandbox`], #1004): the kernel has a Landlock ABI the sandbox accepts. Absent from an older helper and on a
/// kernel without Landlock: `atlas crew status` reports the sandbox off.
pub const CAP_WRITE_SANDBOX: &str = "write_sandbox";

/// Listed instead of [`CAP_WRITE_SANDBOX`] when the kernel has no Landlock the sandbox accepts, and [`CAP_NO_CGROUP`] when the helper has no
/// cgroup v2 to give a task a cgroup of its own: they name what is missing in `atlas crew status`, not something the helper can do.
pub const CAP_NO_LANDLOCK: &str = "no_landlock";
/// See [`CAP_NO_LANDLOCK`].
pub const CAP_NO_CGROUP: &str = "no_cgroup_v2";
/// The helper knows `ATLAS_START_IN` (`engine::launch::START_IN`): a process marked with it starts in the helper's
/// empty folder. hostd starts no such process through a helper that does not say so.
pub const CAP_START_IN: &str = "start_in";
/// The helper says in [`Response::Exit`] whose session it is: a hostd that starts after another asks before it takes a
/// turn's session up, as a helper that restarted numbers its sessions again.
pub const CAP_SESSION_PID: &str = "session_pid";

/// A task of a crewmate, as the helper knows it from the spawn that started its agent.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TaskRef {
    /// The crewmate's user (`atlas-cm-<slug>`).
    pub user: String,
    /// The task id the spawn was labelled with (`SpawnReq.task`).
    pub task: String,
}

/// The helper's answer. A successful `Spawn` carries one fd next to this message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Response {
    Spawned {
        session: u64,
        pid: u32,
    },
    Done,
    Exit {
        exited: bool,
        code: Option<i32>,
        /// The kernel killed this session's crewmate for memory while it ran (`memory.events`
        /// `oom_kill` grew), with `cap` the limit it ran under. Absent from an older helper.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oom_cap: Option<u64>,
        /// Which setting set `oom_cap` (#807). Absent from an older helper: the server's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        oom_source: Option<super::cgroup::CapSource>,
        /// Another session of the same crewmate ran while this one did (`concurrency` above 1, a terminal agent, the
        /// capture runner), so the leaf's kill may not have been this session's process. Absent from an older helper:
        /// false.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        oom_shared: bool,
        /// The process the session was started as ([`CAP_SESSION_PID`]). Absent from an older helper: 0.
        #[serde(default)]
        pid: u32,
    },
    /// Answer to `MemoryCap` and `SetMemoryCap`.
    MemoryCap(super::cgroup::Status),
    /// Answer to `SetUserLimits` and `Controllers`.
    Controllers(super::limits::Controllers),
    /// Answer to `LeafStats`.
    LeafStats(super::limits::LeafStats),
    Cwd {
        path: String,
    },
    /// Answer to `Git`: how it ended and its stderr (the end of it); stdout is the fd that comes with
    /// this reply, rewound to its start. `code` is `None` when a signal ended it.
    Git {
        code: Option<i32>,
        stderr: String,
        timed_out: bool,
    },
    /// Answer to `ReadFile`: how the reader ended (`0`: the file's bytes are the fd that comes with this reply, rewound to its start;
    /// anything else: not a regular file, not readable, or over [`READ_MAX`]).
    File {
        code: Option<i32>,
        timed_out: bool,
    },
    /// Answer to `Version`. `caps` and `warnings` are absent from an older helper.
    Version {
        version: String,
        #[serde(default)]
        caps: Vec<String>,
        /// Things hostd should audit: a state file the helper could not read and ignored.
        #[serde(default)]
        warnings: Vec<String>,
    },
    /// Answer to `PeerTask`: the owner of the connection (`None`: no such connection in any live task's network
    /// view), how many processes held its socket, and the distinct live tasks they descend from.
    PeerTask {
        user: Option<String>,
        holders: usize,
        tasks: Vec<TaskRef>,
    },
    /// Answer to `PeerTask` when the helper already runs as many lookups as it allows: try again in a moment. Typed, so
    /// nothing reads an error text to tell it from a refusal.
    Busy,
    /// Answer to `PeerTask` when the lookup ran out of its time budget by a little: the machine is loaded, the call is not
    /// to blame. Typed, so that hostd tells it from a full helper ([`Response::Busy`]) in its audit and asks again for a short
    /// while. A lookup that ran far past its budget (a flood) is an [`Response::Error`].
    Slow,
    /// The request was refused or failed; `reason` is for humans and logs.
    Error {
        reason: String,
    },
}
