//! hostd's side of the spawn helper: ask it to start a crewmate's process and get the pty master (or
//! one end of a socketpair) back. Blocking, one connection per request: nothing to keep in step
//! across a helper restart, and every caller is already on a blocking thread or can use one.

use std::io;
use std::net::SocketAddr;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::cgroup::Oom;
use super::protocol::{GitReq, READ_MAX, ReadReq, Request, Response, SpawnReq, TaskRef};
use super::wire;

/// A reply is not expected to take long (the helper only forks); a helper that does not answer in
/// this time is as good as down.
const REPLY_TIMEOUT: Duration = Duration::from_secs(10);

/// How long hostd waits for the answer to `EndTask`: the helper spends up to [`super::cgroup::END_TASK_BUDGET`] on it (each gate's
/// leaf and the task's cgroup share that), so a slow end that succeeds is not given up on, which would leave the tree of a task whose
/// processes are gone.
const END_TASK_REPLY: Duration = Duration::from_secs(60);

/// How a git run ended, with what it wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOut {
    /// Exit code; `None` when a signal ended it (the deadline's kill, the size limit).
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    /// The end of stderr.
    pub stderr: String,
    pub timed_out: bool,
}

/// What the helper says about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub version: String,
    pub caps: Vec<String>,
    pub warnings: Vec<String>,
}

/// What the helper found out about the process on the other end of a hook connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTask {
    pub user: Option<String>,
    pub holders: usize,
    pub tasks: Vec<TaskRef>,
}

/// What the helper reported about a spawned process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spawned {
    pub session: u64,
    pub pid: u32,
}

/// A handle on the helper's socket. Cheap to clone: it is a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    path: PathBuf,
}

impl Client {
    pub fn at(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    fn call(&self, req: &Request) -> io::Result<(Response, Vec<OwnedFd>)> {
        self.call_within(req, REPLY_TIMEOUT)
    }

    fn call_within(&self, req: &Request, wait: Duration) -> io::Result<(Response, Vec<OwnedFd>)> {
        let conn = UnixStream::connect(&self.path)?;
        conn.set_read_timeout(Some(wait))?;
        conn.set_write_timeout(Some(REPLY_TIMEOUT))?;
        wire::send(&conn, req, &[])?;
        let f = wire::recv::<Response>(&conn)?.ok_or_else(|| {
            // The helper closes without a word on a peer it does not serve.
            io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the spawn helper closed the connection (is this user allowed to use it?)",
            )
        })?;
        Ok((f.msg, f.fds))
    }

    /// Run git as the crewmate and wait for it. The helper ends it at `req.timeout_secs`; this waits a
    /// little longer than that for the answer.
    pub fn git(&self, req: &GitReq) -> io::Result<GitOut> {
        use std::io::Read;
        let wait = Duration::from_secs(req.timeout_secs) + REPLY_TIMEOUT;
        match self.call_within(&Request::Git(req.clone()), wait)? {
            (
                Response::Git {
                    code,
                    stderr,
                    timed_out,
                },
                mut fds,
            ) if fds.len() == 1 => {
                let mut stdout = Vec::new();
                // One byte over the helper's own limit is already an error, never a silent cut.
                std::fs::File::from(fds.remove(0))
                    .take(super::git::MAX_OUTPUT + 1)
                    .read_to_end(&mut stdout)?;
                if stdout.len() as u64 > super::git::MAX_OUTPUT {
                    return Err(io::Error::other("git wrote more than the helper allows"));
                }
                Ok(GitOut {
                    code,
                    stdout,
                    stderr,
                    timed_out,
                })
            }
            (Response::Git { .. }, fds) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the helper sent {} fds with a git reply, expected 1",
                    fds.len()
                ),
            )),
            (other, _) => Err(unexpected(other)),
        }
    }

    /// The file at `path` as the crewmate `user` reads it, at most [`READ_MAX`] bytes: an error when it is not a regular file, the
    /// crewmate cannot read it, or it is longer.
    pub fn read_file(&self, user: &str, path: &str) -> io::Result<Vec<u8>> {
        use std::io::Read;
        let req = Request::ReadFile(ReadReq {
            user: user.into(),
            path: path.into(),
        });
        match self.call_within(&req, Duration::from_secs(30))? {
            (Response::File { code, timed_out }, mut fds) if fds.len() == 1 => {
                if timed_out || code != Some(0) {
                    return Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "not a regular file this crewmate can read",
                    ));
                }
                let mut bytes = Vec::new();
                std::fs::File::from(fds.remove(0))
                    .take(READ_MAX + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > READ_MAX {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "file over the size cap",
                    ));
                }
                Ok(bytes)
            }
            (Response::File { .. }, fds) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the helper sent {} fds with a read reply, expected 1",
                    fds.len()
                ),
            )),
            (other, _) => Err(unexpected(other)),
        }
    }

    /// Start `req` as its crewmate. The fd is the pty master (`Mode::Pty`) or hostd's end of the
    /// socketpair (`Mode::Pipe`).
    pub fn spawn(&self, req: &SpawnReq) -> io::Result<(Spawned, OwnedFd)> {
        // An older helper would start the process in its `cwd` and say nothing. Asked at each such start, not kept: a
        // helper can be replaced under a running hostd.
        if req.env.contains_key(crate::crew::engine::launch::START_IN) && !self.starts_in()? {
            return Err(io::Error::other(crate::crew::engine::coded(
                crate::crew::engine::codes::HELPER_OUTDATED,
                crate::crew::engine::launch::HELPER_OUTDATED,
            )));
        }
        let answer = self.call(&Request::Spawn(req.clone()))?;
        self.spawned(answer)
    }

    /// The helper's answer to a spawn, as the caller's handle on it.
    fn spawned(&self, answer: (Response, Vec<OwnedFd>)) -> io::Result<(Spawned, OwnedFd)> {
        match answer {
            (Response::Spawned { session, pid }, mut fds) if fds.len() == 1 => {
                Ok((Spawned { session, pid }, fds.remove(0)))
            }
            (Response::Spawned { session, .. }, fds) => {
                // The process exists and nobody will hold its session: end it here, or nothing does.
                let _ = self.signal(session, atlas_core::sys::SIGKILL);
                Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("the helper sent {} fds with a spawn, expected 1", fds.len()),
                ))
            }
            (other, _) => Err(unexpected(other)),
        }
    }

    /// Signal a session's process (`sig` is one of `validate::SIGNALS`).
    pub fn signal(&self, session: u64, sig: i32) -> io::Result<()> {
        match self.call(&Request::Signal { session, sig })?.0 {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// `(exited, code)` of a session. An unknown session (the helper restarted) is an error the
    /// caller answers by watching the pid.
    pub fn wait(&self, session: u64) -> io::Result<(bool, Option<i32>)> {
        self.wait_oom(session).map(|(e, c, _)| (e, c))
    }

    /// [`Client::wait`] plus the cap the session was OOM-killed under and the setting that set it, if it was.
    pub fn wait_oom(&self, session: u64) -> io::Result<(bool, Option<i32>, Option<Oom>)> {
        match self.call(&Request::Wait { session })?.0 {
            Response::Exit {
                exited,
                code,
                oom_cap,
                oom_source,
                oom_shared,
                ..
            } => Ok((
                exited,
                code,
                oom_cap.map(|cap| Oom {
                    cap,
                    source: oom_source.unwrap_or_default(),
                    shared: oom_shared,
                }),
            )),
            other => Err(unexpected(other)),
        }
    }

    /// The process `session` was started as; 0 from a helper that does not say ([`CAP_SESSION_PID`]).
    ///
    /// [`CAP_SESSION_PID`]: super::protocol::CAP_SESSION_PID
    pub fn session_pid(&self, session: u64) -> io::Result<u32> {
        match self.call(&Request::Wait { session })?.0 {
            Response::Exit { pid, .. } => Ok(pid),
            other => Err(unexpected(other)),
        }
    }

    /// Whether agents run under a memory cap.
    pub fn memory_cap(&self) -> io::Result<super::cgroup::Status> {
        match self.call(&Request::MemoryCap)?.0 {
            Response::MemoryCap(s) => Ok(s),
            other => Err(unexpected(other)),
        }
    }

    /// The version of the running helper (an older one answers an error: it does not know the question).
    pub fn version(&self) -> io::Result<String> {
        self.about().map(|a| a.version)
    }

    /// Whether the helper starts a marked process in its own empty folder ([`super::protocol::CAP_START_IN`]).
    pub fn starts_in(&self) -> io::Result<bool> {
        let about = self.about()?;
        Ok(about
            .caps
            .iter()
            .any(|c| c == super::protocol::CAP_START_IN))
    }

    /// The helper's version, what it can do and what it wants hostd to audit.
    pub fn about(&self) -> io::Result<About> {
        match self.call(&Request::Version)?.0 {
            Response::Version {
                version,
                caps,
                warnings,
            } => Ok(About {
                version,
                caps,
                warnings,
            }),
            other => Err(unexpected(other)),
        }
    }

    /// Which tasks hold the loopback connection `peer` made to `local` (#951). Only for a helper whose
    /// [`About::caps`] has `peer_task`: an older one closes the connection on a request it does not know.
    pub fn peer_task(
        &self,
        user: &str,
        peer: SocketAddr,
        local: SocketAddr,
    ) -> io::Result<PeerTask> {
        let user = user.to_string();
        match self.call(&Request::PeerTask { user, peer, local })?.0 {
            Response::PeerTask {
                user,
                holders,
                tasks,
            } => Ok(PeerTask {
                user,
                holders,
                tasks,
            }),
            Response::Busy => Err(io::Error::other(HelperBusy)),
            Response::Slow => Err(io::Error::other(HelperSlow)),
            other => Err(unexpected(other)),
        }
    }

    /// Set the cap of every agent, in bytes.
    pub fn set_memory_cap(&self, bytes: u64) -> io::Result<super::cgroup::Status> {
        match self.call(&Request::SetMemoryCap { bytes })?.0 {
            Response::MemoryCap(s) => Ok(s),
            other => Err(unexpected(other)),
        }
    }

    /// Set the memory budget of every heavy job together, in bytes (an older helper answers an error: it has no heavy
    /// node and runs a gate in the crewmate's own leaf).
    pub fn set_heavy_memory(&self, bytes: u64) -> io::Result<super::cgroup::Status> {
        match self.call(&Request::SetHeavyMemory { bytes })?.0 {
            Response::MemoryCap(s) => Ok(s),
            other => Err(unexpected(other)),
        }
    }

    /// Give `user`'s leaf a cap of its own, or with `None` the common one (#807); `source` names the setting.
    pub fn set_user_memory_cap(
        &self,
        user: &str,
        bytes: Option<u64>,
        source: super::cgroup::CapSource,
    ) -> io::Result<super::cgroup::Status> {
        let user = user.to_string();
        match self
            .call(&Request::SetUserMemoryCap {
                user,
                bytes,
                source,
            })?
            .0
        {
            Response::MemoryCap(s) => Ok(s),
            other => Err(unexpected(other)),
        }
    }

    /// Give `user`'s leaf its CPU and disk caps (`Limits::default()` takes them all off) and learn what this machine can
    /// apply (#710). An older helper answers an error: it does not know the request.
    pub fn set_user_limits(
        &self,
        user: &str,
        limits: super::limits::Limits,
    ) -> io::Result<super::limits::Controllers> {
        match self
            .call(&Request::SetUserLimits {
                user: user.to_string(),
                limits,
            })?
            .0
        {
            Response::Controllers(c) => Ok(c),
            other => Err(unexpected(other)),
        }
    }

    /// What CPU and disk limits the helper can apply on this machine.
    pub fn controllers(&self) -> io::Result<super::limits::Controllers> {
        match self.call(&Request::Controllers)?.0 {
            Response::Controllers(c) => Ok(c),
            other => Err(unexpected(other)),
        }
    }

    /// What `user`'s leaf has used: CPU, memory, disk.
    pub fn leaf_stats(&self, user: &str) -> io::Result<super::limits::LeafStats> {
        match self
            .call(&Request::LeafStats {
                user: user.to_string(),
            })?
            .0
        {
            Response::LeafStats(s) => Ok(s),
            other => Err(unexpected(other)),
        }
    }

    /// Ask the helper to end `pid`, a process of `user` that holds slot `slot` of the heavy queue past its limit. The
    /// helper proves it; a pid it cannot prove is an error and nothing is signalled.
    pub fn end_heavy(&self, user: &str, pid: u32, slot: u32) -> io::Result<()> {
        match self
            .call(&Request::EndHeavy {
                user: user.to_string(),
                pid,
                slot,
            })?
            .0
        {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// The working directory of a session's process.
    pub fn cwd(&self, session: u64) -> io::Result<String> {
        match self.call(&Request::Cwd { session })?.0 {
            Response::Cwd { path } => Ok(path),
            other => Err(unexpected(other)),
        }
    }

    /// Start `user`'s container daemon (see [`Request::ContainersUp`]); returns when its socket is there.
    pub fn containers_up(&self, user: &str) -> io::Result<()> {
        match self
            .call(&Request::ContainersUp {
                user: user.to_string(),
            })?
            .0
        {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// End `user`'s container daemon and its containers.
    pub fn containers_down(&self, user: &str) -> io::Result<()> {
        match self
            .call(&Request::ContainersDown {
                user: user.to_string(),
            })?
            .0
        {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// End every process of one task of the crewmate `user` (`Request::EndTask`) and wait until none is left.
    pub fn end_task(&self, user: &str, task: &str) -> io::Result<()> {
        match self
            .call_within(
                &Request::EndTask {
                    user: user.to_string(),
                    task: task.to_string(),
                },
                END_TASK_REPLY,
            )?
            .0
        {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// End every process of a crewmate's user.
    pub fn reap(&self, user: &str) -> io::Result<()> {
        match self
            .call(&Request::Reap {
                user: user.to_string(),
            })?
            .0
        {
            Response::Done => Ok(()),
            other => Err(unexpected(other)),
        }
    }

    /// Block until a session's process exits; its code when the helper knows it. Polls the helper
    /// (a few times a second), because a connection held open per session would be one more thing
    /// to lose when the helper restarts. `None` once the helper no longer knows the session (it
    /// restarted: the caller then watches the pid), or stays unreachable for [`GIVE_UP`].
    pub fn wait_exit(&self, session: u64) -> Option<i32> {
        let mut down_since: Option<std::time::Instant> = None;
        loop {
            match self.wait(session) {
                Ok((true, code)) => return code,
                Ok((false, _)) => down_since = None,
                Err(e) if is_unknown_session(&e) => return None,
                // Connection refused while systemd restarts the helper: keep trying for a while.
                Err(_) => {
                    let t = *down_since.get_or_insert_with(std::time::Instant::now);
                    if t.elapsed() > GIVE_UP {
                        return None;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// How long [`Client::wait_exit`] tolerates an unreachable helper before it stops waiting.
const GIVE_UP: Duration = Duration::from_secs(30);

/// The helper answers `Error{ "unknown session N" }` for a session it does not have (after a restart).
pub fn is_unknown_session(e: &io::Error) -> bool {
    e.to_string().starts_with("unknown session")
}

/// The helper's typed answer that it runs as many hook lookups as it allows. Its own error type, matched by [`is_busy`]: an
/// error kind would not do, because a read that times out (a helper that hangs) is `WouldBlock` too.
#[derive(Debug)]
pub struct HelperBusy;

impl std::fmt::Display for HelperBusy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the spawn helper is running as many hook lookups as it allows")
    }
}

impl std::error::Error for HelperBusy {}

/// The helper's typed answer that a lookup ran out of its time budget by a little (load). Matched by [`is_slow`].
#[derive(Debug)]
pub struct HelperSlow;

impl std::fmt::Display for HelperSlow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the spawn helper's lookup ran out of time")
    }
}

impl std::error::Error for HelperSlow {}

/// Whether `e` is the helper's `Slow` answer, and nothing else.
pub fn is_slow(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<HelperSlow>())
}

/// Whether `e` is the helper's `Busy` answer, and nothing else.
pub fn is_busy(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<HelperBusy>())
}

fn unexpected(r: Response) -> io::Error {
    match r {
        Response::Error { reason } => io::Error::other(reason),
        other => io::Error::new(
            io::ErrorKind::InvalidData,
            format!("unexpected reply from the spawn helper: {other:?}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::spawn::protocol::Mode;

    // #1574: a hostd that starts after another takes an own-user turn's session up only when the helper still has that
    // very process. And hostd's end of one engine's socket, which the keeper keeps a copy of, reaches no engine.
    #[test]
    fn a_later_client_learns_whose_a_session_is_and_no_engine_holds_hostds_end_of_another() {
        let r = crate::crew::spawn::testing::rig();
        r.engine("claude", "exec /bin/sleep 600");
        let req = SpawnReq {
            user: crate::crew::spawn::testing::USER.into(),
            argv: vec!["claude".into()],
            env: Default::default(),
            cwd: r.work().to_string_lossy().into_owned(),
            mode: Mode::Pipe,
            cols: 80,
            rows: 24,
            task: None,
        };
        let (first, held) = r.client.spawn(&req).unwrap();
        let later = Client::at(&r.setup().socket);
        assert_eq!(later.session_pid(first.session).unwrap(), first.pid);
        assert!(later.session_pid(first.session + 100).is_err());
        #[cfg(target_os = "linux")]
        {
            use std::io::Read;
            use std::os::fd::AsRawFd;
            let kept = held.try_clone().unwrap();
            let ends: Vec<String> = [&held, &kept]
                .iter()
                .map(|fd| {
                    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
                        .unwrap()
                        .to_string_lossy()
                        .into_owned()
                })
                .collect();
            r.engine("claude", "exec /bin/sh -c '/bin/ls -l /proc/$$/fd'");
            let (_, out) = r.client.spawn(&req).unwrap();
            let mut seen = String::new();
            let _ = std::fs::File::from(out).read_to_string(&mut seen);
            assert!(seen.contains("socket:["), "{seen}");
            for end in &ends {
                assert!(!seen.contains(end.as_str()), "{end}: {seen}");
            }
        }
        drop(held);
        later
            .signal(first.session, atlas_core::sys::SIGKILL)
            .unwrap();
    }

    // The helper starts the process before it answers, so an answer the client cannot use (here: no fd) must not leave
    // that process running with nobody holding its session: the answer names the session, and the client ends it.
    #[test]
    fn an_answer_with_the_wrong_number_of_fds_ends_the_process_it_announced() {
        let r = crate::crew::spawn::testing::rig();
        r.engine("claude", "/bin/sleep 600");
        let req = SpawnReq {
            user: crate::crew::spawn::testing::USER.into(),
            argv: vec!["claude".into()],
            env: Default::default(),
            cwd: r.work().to_string_lossy().into_owned(),
            mode: Mode::Pipe,
            cols: 80,
            rows: 24,
            task: None,
        };
        let (answer, fds) = r.client.call(&Request::Spawn(req)).unwrap();
        let Response::Spawned { session, .. } = answer else {
            panic!("{answer:?}")
        };
        drop(fds);
        let e = r
            .client
            .spawned((Response::Spawned { session, pid: 0 }, vec![]))
            .unwrap_err();
        assert!(e.to_string().contains("0 fds"), "{e}");
        let start = std::time::Instant::now();
        while !r.client.wait(session).unwrap().0 {
            assert!(
                start.elapsed() < atlas_core::scaling::HANG,
                "the announced process is still running"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
