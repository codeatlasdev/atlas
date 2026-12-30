use super::*;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE};
use windows_sys::Win32::System::Threading::{
    GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// Out of a job object that would kill the child with us (terminals and IDEs run their
/// children in one). Spawning fails when the job forbids it: retry without.
pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;

/// `CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW`: no Ctrl-C from our console group, and a
/// console of its own that nobody sees, which its own children inherit (so they never flash
/// a window either). Not `DETACHED_PROCESS`: a console-less parent makes every console child
/// open a visible window.
pub const DETACHED: u32 = 0x0000_0200 | CREATE_NO_WINDOW;

pub fn keep_handles() {
    use windows_sys::Win32::Foundation::{
        GetHandleInformation, HANDLE_FLAG_INHERIT, SetHandleInformation,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    let mut left = 0;
    // SAFETY: the pseudo handle of this process and a count to fill in.
    if unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut left) } == 0 {
        return;
    }
    // Handle values are multiples of four, handed out from the lowest: every one of a new process is in here.
    for value in (4..0x1_0000_usize).step_by(4) {
        if left == 0 {
            return;
        }
        let (h, mut flags) = (value as HANDLE, 0);
        // SAFETY: only asks about a handle value; one that is not open is an error.
        if unsafe { GetHandleInformation(h, &mut flags) } == 0 {
            continue;
        }
        left -= 1;
        if flags & HANDLE_FLAG_INHERIT != 0 {
            // SAFETY: changes the flag of a handle that is open; what it refers to is not touched.
            unsafe { SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) };
        }
    }
}

#[cfg(test)]
mod handle_tests {
    use std::io::{Read, Write};
    use std::os::windows::io::{AsRawHandle, FromRawHandle};
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::System::Pipes::CreatePipe;

    /// #1590: what a child leaves running holds no pipe of ours, so its reader sees the end when we close our side.
    #[test]
    fn a_child_does_not_get_a_pipe_its_parent_was_born_with() {
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: std::ptr::null_mut(),
            bInheritHandle: 1,
        };
        let (mut r, mut w): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: both ends are filled in on success and owned by the files made of them.
        let (mut read, mut write) = unsafe {
            assert_ne!(CreatePipe(&mut r, &mut w, &sa, 0), 0);
            (
                std::fs::File::from_raw_handle(r.cast()),
                std::fs::File::from_raw_handle(w.cast()),
            )
        };
        super::keep_handles();
        let mut cmd = super::shell("ping -n 20 127.0.0.1 >nul");
        let mut child = crate::sys::spawn_detached(&mut cmd).unwrap();
        write.write_all(b"done").unwrap();
        assert_eq!(write.as_raw_handle(), w.cast());
        drop(write);
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut all = String::new();
            let _ = read.read_to_string(&mut all);
            let _ = tell.send(all);
        });
        let all = told.recv_timeout(std::time::Duration::from_secs(10));
        super::kill_tree(child.id());
        let _ = child.wait();
        assert_eq!(all.as_deref(), Ok("done"), "the child holds the pipe open");
    }
}

/// An open process handle, closed on drop.
pub(crate) struct Proc(HANDLE);

impl Proc {
    pub(crate) fn open(pid: u32, access: u32) -> Option<Self> {
        if pid == 0 {
            return None;
        }
        // SAFETY: OpenProcess has no memory preconditions; a null handle means failure.
        let h = unsafe { OpenProcess(access, 0, pid) };
        (!h.is_null()).then_some(Self(h))
    }
    pub(crate) fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        // SAFETY: we own the handle.
        unsafe { CloseHandle(self.0) };
    }
}

pub fn pid_alive(pid: u32) -> bool {
    let Some(p) = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        // Access denied still means it exists.
        return io::Error::last_os_error().raw_os_error() == Some(5);
    };
    let mut code = 0u32;
    // SAFETY: valid handle and out pointer.
    unsafe { GetExitCodeProcess(p.raw(), &mut code) != 0 && code == STILL_ACTIVE as u32 }
}

pub fn terminate(pid: u32) -> bool {
    force_kill(pid)
}

pub fn force_kill(pid: u32) -> bool {
    if pid == std::process::id() {
        return false;
    }
    // Defence in depth (#520): whatever walked here, never end the system or the interactive session.
    let system = exe_path(pid).is_some_and(|p| super::is_system_image(&p.to_string_lossy()));
    if system {
        return false;
    }
    let Some(p) = Proc::open(pid, PROCESS_TERMINATE) else {
        return false;
    };
    // SAFETY: valid handle opened with PROCESS_TERMINATE.
    unsafe { TerminateProcess(p.raw(), 1) != 0 }
}

pub fn file_identity(f: &File) -> Option<(u64, u64)> {
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // SAFETY: zeroed out struct; the handle is open for the lifetime of `f`.
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(f.as_raw_handle() as HANDLE, &mut info) } == 0 {
        return None;
    }
    let index = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    Some((info.dwVolumeSerialNumber as u64, index))
}

/// Rename `from` over `to` with POSIX semantics (`FILE_RENAME_FLAG_POSIX_SEMANTICS`): one call in which the
/// name `to` goes from the old file to the new one, even while readers hold the old one open (an open of the name
/// can still land inside the call and find it missing, rarely: see [`super::replace_file`]). `std::fs::rename`
/// is `MoveFileExW(MOVEFILE_REPLACE_EXISTING)`, which Windows documents without that guarantee: a reader opening
/// the name meanwhile can find it missing (`NotFound`) or, the old file being delete-pending, be refused (`Access
/// is denied`) (#545). The retry loop and what follows a refusal are in [`super::replace_file_via`]. (`ReplaceFileW`
/// is no better: measured on a Windows runner, a reader opening the name all along got `NotFound` in a third of
/// its opens and "sharing violation" in another 6%, #744.)
pub fn replace_file(from: &Path, to: &Path, budget: super::RetryBudget) -> io::Result<()> {
    super::replace_file_via(from, to, budget, posix_rename)
}

pub(super) fn posix_rename(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_RENAME_INFO, FileRenameInfoEx, SetFileInformationByHandle,
    };
    const REPLACE_IF_EXISTS: u32 = 0x1; // FILE_RENAME_FLAG_REPLACE_IF_EXISTS
    const POSIX_SEMANTICS: u32 = 0x2; // FILE_RENAME_FLAG_POSIX_SEMANTICS

    // A rename by handle takes a full name: the parent in its verbatim form, then the file.
    let name = to
        .file_name()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let parent = to.parent().filter(|p| !p.as_os_str().is_empty());
    let full = std::fs::canonicalize(parent.unwrap_or(Path::new(".")))?.join(name);
    let wide: Vec<u16> = full.as_os_str().encode_wide().collect();
    let name_bytes = wide.len() * 2;

    // The struct ends in a variable-length name: a u64-aligned buffer big enough for the header and the name.
    let header = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let size = header + name_bytes + 2;
    let mut buf = vec![0u64; size.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buf` is zeroed, aligned for the struct and `size` bytes long; every write stays inside it, and
    // the name (a NUL after it already, the buffer being zeroed) is copied to where `FileName` starts.
    unsafe {
        (*info).Anonymous.Flags = REPLACE_IF_EXISTS | POSIX_SEMANTICS;
        (*info).FileNameLength = name_bytes as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            buf.as_mut_ptr().cast::<u8>().add(header).cast::<u16>(),
            wide.len(),
        );
    }
    // DELETE is the access a rename needs; the share mode stays the default (read, write, delete) so a
    // concurrent reader of `from` is not locked out either.
    let src = std::fs::OpenOptions::new().access_mode(DELETE).open(from)?;
    // SAFETY: the handle is open for the lifetime of `src`; `buf` holds a complete FILE_RENAME_INFO of `size` bytes.
    let ok = unsafe {
        SetFileInformationByHandle(
            src.as_raw_handle() as HANDLE,
            FileRenameInfoEx,
            buf.as_ptr().cast(),
            size as u32,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn outlives_parent() -> bool {
    true
}

pub fn parent_pid() -> u32 {
    let me = std::process::id();
    process_rows()
        .into_iter()
        .find(|r| r.pid == me)
        .map_or(0, |r| r.ppid)
}

pub fn try_lock(file: &File) -> io::Result<bool> {
    use windows_sys::Win32::Storage::FileSystem::{
        LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, LockFileEx,
    };
    use windows_sys::Win32::System::IO::OVERLAPPED;
    // SAFETY: zeroed OVERLAPPED is valid; offset set below.
    let mut ov: OVERLAPPED = unsafe { std::mem::zeroed() };
    // One byte at offset 2^63: past any real content, so readers of the file are not blocked.
    ov.Anonymous.Anonymous.Offset = 0;
    ov.Anonymous.Anonymous.OffsetHigh = 0x8000_0000;
    // SAFETY: the handle is open for the lifetime of `file`; `ov` outlives the call.
    let ok = unsafe {
        LockFileEx(
            file.as_raw_handle() as HANDLE,
            LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
            0,
            1,
            0,
            &mut ov,
        )
    };
    if ok != 0 {
        return Ok(true);
    }
    let e = io::Error::last_os_error();
    // ERROR_LOCK_VIOLATION
    if e.raw_os_error() == Some(33) {
        Ok(false)
    } else {
        Err(e)
    }
}

pub fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    for chunk in buf.chunks_mut(u32::MAX as usize) {
        // SAFETY: chunk is valid for its length.
        let st = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if st != 0 {
            return Err(io::Error::other(format!("BCryptGenRandom: {st:#x}")));
        }
    }
    Ok(())
}

pub fn hostname() -> Option<String> {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty())
}

/// Windows has no load average.
pub fn load_avg() -> Option<(f64, f64, f64)> {
    None
}

fn mem_status() -> Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    // SAFETY: an all-zero MEMORYSTATUSEX is valid; dwLength is set before the call as required.
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    // SAFETY: `m` is a valid, correctly sized MEMORYSTATUSEX.
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then_some(m)
}

pub fn mem_available_pct() -> Option<u8> {
    pct_of(mem_status())
}

fn pct_of(m: Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX>) -> Option<u8> {
    let m = m?;
    (m.ullTotalPhys > 0)
        .then(|| (m.ullAvailPhys.saturating_mul(100) / m.ullTotalPhys).min(100) as u8)
}

pub fn mem_level() -> Option<super::PressureLevel> {
    level_of(mem_status())
}

fn level_of(
    m: Option<windows_sys::Win32::System::SystemInformation::MEMORYSTATUSEX>,
) -> Option<super::PressureLevel> {
    let m = m?;
    super::commit_level(
        m.ullTotalPageFile.saturating_sub(m.ullAvailPageFile),
        m.ullTotalPageFile,
    )
}

pub fn swap_used_bytes() -> Option<u64> {
    None
}

pub fn mem_footprint(_pid: u32) -> Option<u64> {
    None
}

pub fn mem_total_bytes() -> Option<u64> {
    mem_status().map(|m| m.ullTotalPhys).filter(|t| *t > 0)
}

pub fn exe_path(pid: u32) -> Option<PathBuf> {
    let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: buf is valid for `len` u16s; len is updated to the written length.
    let ok = unsafe { QueryFullProcessImageNameW(p.raw(), 0, buf.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| std::ffi::OsString::from_wide(&buf[..len as usize]).into())
}

pub fn command_line(pid: u32) -> Option<String> {
    use windows_sys::Wdk::System::Threading::NtQueryInformationProcess;
    use windows_sys::Win32::Foundation::UNICODE_STRING;
    // ProcessCommandLineInformation (Windows 8.1+): a UNICODE_STRING followed by its buffer.
    const PROCESS_COMMAND_LINE_INFORMATION: i32 = 60;
    let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut need = 0u32;
    // SAFETY: a null buffer of length 0 only asks for the size.
    unsafe {
        NtQueryInformationProcess(
            p.raw(),
            PROCESS_COMMAND_LINE_INFORMATION,
            std::ptr::null_mut(),
            0,
            &mut need,
        )
    };
    if need == 0 {
        return None;
    }
    // u64 storage keeps the UNICODE_STRING header aligned.
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    // SAFETY: buf holds `need` bytes.
    let st = unsafe {
        NtQueryInformationProcess(
            p.raw(),
            PROCESS_COMMAND_LINE_INFORMATION,
            buf.as_mut_ptr().cast(),
            need,
            &mut need,
        )
    };
    if st != 0 {
        return None;
    }
    // SAFETY: on success the buffer starts with a UNICODE_STRING whose Buffer points inside it.
    let s = unsafe { &*(buf.as_ptr() as *const UNICODE_STRING) };
    if s.Buffer.is_null() {
        return None;
    }
    // SAFETY: Length bytes of UTF-16 at Buffer, inside `buf`.
    let wide = unsafe { std::slice::from_raw_parts(s.Buffer, s.Length as usize / 2) };
    Some(String::from_utf16_lossy(wide))
}

pub fn detach(cmd: &mut std::process::Command) {
    cmd.creation_flags(DETACHED);
}

pub fn detach_tokio(cmd: &mut tokio::process::Command) {
    cmd.creation_flags(DETACHED);
}

fn comspec() -> std::ffi::OsString {
    std::env::var_os("ComSpec").unwrap_or_else(|| "cmd.exe".into())
}

/// `/s /c "<script>"`: with `/s`, cmd strips exactly the outer quotes and runs the rest
/// verbatim, so the script keeps its own quoting. `raw_arg` stops Rust from re-escaping it.
fn cmd_tail(script: &str) -> String {
    format!("/d /s /c \"{script}\"")
}

pub fn shell(script: &str) -> std::process::Command {
    let mut c = std::process::Command::new(comspec());
    c.raw_arg(cmd_tail(script));
    c
}

pub fn shell_tokio(script: &str) -> tokio::process::Command {
    let mut c = tokio::process::Command::new(comspec());
    c.raw_arg(cmd_tail(script));
    c
}

/// Snapshot of every process (`CreateToolhelp32Snapshot`). Empty on failure.
pub fn process_rows() -> Vec<ProcRow> {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: no preconditions; INVALID_HANDLE_VALUE means failure.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE {
        return Vec::new();
    }
    let mut out = Vec::new();
    // SAFETY: zeroed PROCESSENTRY32W with dwSize set is the documented input.
    let mut e: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: valid snapshot handle and entry.
    let mut ok = unsafe { Process32FirstW(snap, &mut e) };
    while ok != 0 {
        let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(0);
        out.push(ProcRow {
            pid: e.th32ProcessID,
            ppid: e.th32ParentProcessID,
            exe: String::from_utf16_lossy(&e.szExeFile[..end]),
        });
        // SAFETY: as above.
        ok = unsafe { Process32NextW(snap, &mut e) };
    }
    // SAFETY: we own the snapshot handle.
    unsafe { CloseHandle(snap) };
    out
}

/// Every live descendant of `root` (not `root`), parents before children; none when `root` is not
/// running. See [`super::descendants_by`].
pub fn descendants(root: u32, rows: &[ProcRow]) -> Vec<u32> {
    super::descendants_by(root, rows, &start_time_secs)
}

/// End `root` and its whole tree (Windows has no process groups to signal). Never ourselves or
/// an ancestor of ours, and nothing when no process object has `root`'s pid: after the last handle of
/// a child is closed its number is anyone's (see [`super::tree_targets`]), so call this while you still
/// hold the `Child` (a running or exited one), never after it was consumed or dropped.
pub fn kill_tree(root: u32) {
    for pid in super::tree_targets(root, std::process::id(), &process_rows(), &start_time_secs) {
        force_kill(pid);
    }
}

/// Creation time of `pid` as Unix seconds.
pub fn start_time_secs(pid: u32) -> Option<u64> {
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    // SAFETY: valid handle and out pointers.
    if unsafe { GetProcessTimes(p.raw(), &mut c, &mut e, &mut k, &mut u) } == 0 {
        return None;
    }
    let ticks = ((c.dwHighDateTime as u64) << 32) | c.dwLowDateTime as u64;
    // FILETIME counts 100 ns since 1601-01-01; Unix time starts 11644473600 s later.
    (ticks / 10_000_000).checked_sub(11_644_473_600)
}

/// CPU time (user + kernel) in milliseconds and working set in bytes of `pid`.
pub fn usage(pid: u32) -> Option<(u64, u64)> {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::Threading::GetProcessTimes;
    let p = Proc::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let z = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut c, mut e, mut k, mut u) = (z, z, z, z);
    // SAFETY: valid handle and out pointers.
    if unsafe { GetProcessTimes(p.raw(), &mut c, &mut e, &mut k, &mut u) } == 0 {
        return None;
    }
    let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | f.dwLowDateTime as u64;
    let cpu_ms = (ft(k) + ft(u)) / 10_000;
    // SAFETY: zeroed counters with cb set is the documented input.
    let mut m: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    m.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    // SAFETY: valid handle and out struct of size cb.
    let ok = unsafe { GetProcessMemoryInfo(p.raw(), &mut m, m.cb) };
    Some((cpu_ms, if ok != 0 { m.WorkingSetSize as u64 } else { 0 }))
}

#[cfg(test)]
mod unreadable {
    use super::*;

    // Windows has no swap figure and no load average: those are null on every call.
    #[test]
    fn a_memory_signal_this_system_cannot_read_is_null_in_the_status_json() {
        assert_eq!(load_avg(), None);
        crate::sys::assert_null_in_status(pct_of(None), level_of(None), swap_used_bytes());
    }
}
