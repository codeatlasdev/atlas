//! Windows: the processes a runner starts for a session (a service, an action, a terminal tab). Each
//! session has a Job Object, which holds everything its root starts, also what a parent that already
//! exited left behind, and each root leads a console process group, which can be asked to exit.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Console::{
    CTRL_BREAK_EVENT, GenerateConsoleCtrlEvent, GetConsoleCP, GetConsoleProcessList,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, PROCESS_SET_QUOTA, PROCESS_TERMINATE,
};

use super::imp::{CREATE_NO_WINDOW, Proc, start_time_secs};

/// A Job Object that ends its processes when its last handle closes, so also when the runner dies.
/// `BREAKAWAY_OK` lets what Atlas detaches on purpose ([`super::spawn_detached`]: hostd, a runner) leave.
struct Job(HANDLE);

// SAFETY: a job handle is a kernel object reference, usable from any thread.
unsafe impl Send for Job {}

impl Job {
    fn new() -> Option<Self> {
        // SAFETY: no name, default security; a null handle means failure.
        let h = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if h.is_null() {
            return None;
        }
        let job = Self(h);
        // SAFETY: an all-zero limit struct is valid; the flags are set below.
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags =
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        // SAFETY: valid job handle, and a struct of the size given.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&limits).cast(),
                size_of_val(&limits) as u32,
            )
        };
        (ok != 0).then_some(job)
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Default)]
struct Session {
    job: Option<Job>,
    /// `(pid, creation time)` of the roots: the only pids that are ever sent a console event.
    leaders: Vec<(u32, Option<u64>)>,
}

fn sessions() -> MutexGuard<'static, HashMap<String, Session>> {
    static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
    SESSIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Spawn `cmd` as the leader of its own console process group, sharing our console when we have one
/// (only then can it be asked to stop; no window appears either way).
pub fn own_group_tokio(cmd: &mut tokio::process::Command) {
    // SAFETY: no preconditions; 0 means this process has no console.
    let hidden = if unsafe { GetConsoleCP() } == 0 {
        CREATE_NO_WINDOW
    } else {
        0
    };
    cmd.creation_flags(CREATE_NEW_PROCESS_GROUP | hidden);
}

/// Put the root `pid`, just spawned with [`own_group_tokio`], into `session`: whatever it starts from
/// now on belongs to the session's job.
pub fn adopt_task(session: &str, pid: u32) {
    let mut all = sessions();
    let s = all.entry(session.to_string()).or_default();
    s.leaders.push((pid, start_time_secs(pid)));
    if s.job.is_none() {
        s.job = Job::new();
    }
    if let (Some(job), Some(p)) = (
        &s.job,
        Proc::open(pid, PROCESS_SET_QUOTA | PROCESS_TERMINATE),
    ) {
        // SAFETY: both handles are open.
        unsafe { AssignProcessToJobObject(job.0, p.raw()) };
    }
}

/// End everything still in `session`'s job.
pub fn end_tasks(session: &str) {
    let ended = sessions().remove(session);
    if let Some(job) = ended.and_then(|s| s.job) {
        // SAFETY: valid job handle.
        unsafe { TerminateJobObject(job.0, 1) };
    }
}

/// Send Ctrl+Break to the group `pid` leads (Node: `SIGBREAK`). False when it cannot be asked: not a
/// root of [`adopt_task`], gone, or not on our console. Both checks matter: an id that leads no group
/// reaches every process of the console, ourselves included.
pub fn ask_to_stop(pid: u32) -> bool {
    let start = start_time_secs(pid);
    if !sessions()
        .values()
        .any(|s| s.leaders.contains(&(pid, start)))
    {
        return false;
    }
    let mut list = vec![0u32; 64];
    let attached = loop {
        // SAFETY: the buffer holds `len` u32s.
        let n = unsafe { GetConsoleProcessList(list.as_mut_ptr(), list.len() as u32) } as usize;
        if n <= list.len() {
            list.truncate(n);
            break list;
        }
        list.resize(n, 0);
    };
    // SAFETY: no memory preconditions.
    attached.contains(&pid) && unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, pid) } != 0
}
