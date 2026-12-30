//! OS primitives the CLI, runtime, hostd and app share, so their call sites stay platform-neutral:
//! pid probes and kills, advisory file locks, randomness, detached spawns and the command shell.
//! Unix keeps its signal and `flock` semantics; Windows maps them onto Win32.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

mod boot;
pub mod dirsize;
mod files;
#[cfg(unix)]
mod private_size;
#[cfg(unix)]
pub use private_size::private_size;
mod machine;
#[cfg(unix)]
mod mapped;
pub mod output;
#[cfg(unix)]
pub mod suite;
pub use boot::{boot_id, release_memory, same_boot};
mod process;
mod process_tree;
mod replace;
mod signal;
mod spawn;
#[cfg(windows)]
mod tasks;

#[cfg_attr(unix, path = "sys/unix.rs")]
#[cfg_attr(windows, path = "sys/windows.rs")]
mod imp;

pub use crate::port_owner::{PortOwner, port_owner};
pub use files::{
    file_identity, is_sticky_dir, no_follow, non_blocking, owner_only, set_file_mode, try_lock,
};
#[cfg(unix)]
pub use imp::account_home;
/// Terminals are a tty only here; ConPTY takes Ctrl-C from its input pipe.
#[cfg(unix)]
pub use imp::interrupt_terminal;
#[cfg(unix)]
pub use imp::signal_name;
#[cfg(target_os = "macos")]
pub use imp::{boot_session_uuid, coalitions, responsible_pid};
/// Only macOS groups processes into coalitions.
#[cfg(not(target_os = "macos"))]
pub fn coalitions(_pid: u32) -> Option<[u64; 2]> {
    None
}
/// Windows has no user database to ask; nothing there registers a service.
#[cfg(windows)]
pub fn account_home() -> Option<PathBuf> {
    None
}
/// Only macOS says who is responsible for a process (see the macOS `responsible_pid`).
#[cfg(not(target_os = "macos"))]
pub fn responsible_pid(_pid: u32) -> Option<u32> {
    None
}
#[cfg(windows)]
use machine::commit_level;
#[cfg(target_os = "macos")]
use machine::macos_level;
#[cfg(any(target_os = "linux", target_os = "android"))]
use machine::parse_meminfo;
pub use machine::{
    PressureLevel, disk_free_pct, disk_space, lower_disk_priority, mem_level, swap_used_bytes,
};
pub use machine::{
    current_user, hostname, load_avg, mem_available_pct, mem_total_bytes, random_bytes, random_hex,
};
#[cfg(not(any(target_os = "macos", windows)))]
use machine::{parse_swap_used, psi_level};
#[cfg(unix)]
pub use mapped::MappedAppend;
pub use process::{LOGIN_VARS, cpu_ms, login_ended, mem_footprint};
pub use process::{
    command_line, exe_path, force_kill, is_program, outlives_parent, parent_pid, pid_alive,
    terminate,
};
#[cfg(any(windows, test))]
pub use process_tree::ProcRow;
#[cfg(windows)]
use process_tree::{descendants_by, is_system_image, tree_targets};
#[cfg(windows)]
use replace::replace_file_via;
pub use replace::{RetryBudget, replace_file, replace_file_with};
#[cfg(test)]
pub(crate) use replace::{planned_waits, refusal};
pub use signal::{StopSignal, stop_sender, track_stop_senders};
#[cfg(unix)]
pub use signal::{interrupted, truncate_on_stop_signal, watch_interrupts};
#[cfg(windows)]
pub use spawn::shell_open;
pub use spawn::{
    CommandExt, detach, detach_tokio, keep_handles, no_new_privs, shell, shell_argv, shell_script,
    shell_tokio, spawn_detached,
};
#[cfg(windows)]
pub use tasks::{adopt_task, ask_to_stop, end_tasks, own_group_tokio};

/// Copy-on-write clone of a directory tree or of one file; `Unsupported` where the file system
/// cannot (never a full copy). See `sys_clone`.
pub use crate::sys_clone::{clone_dir, clone_file};

/// What installing and uninstalling does per OS: `chmod 755`, replacing a possibly running program
/// file, moving the running exe aside, the user's `Path`. See `sys_install`.
pub use crate::sys_install::{
    make_executable, move_running_exe_aside, replace_program, user_path_add, user_path_has,
    user_path_remove,
};

/// Who this process is, signals to a process group (`kill_tree` is the Windows one's twin: the group the root leads
/// here, its descendants there), the umask and Unix socket peers. For the unix-only crew modules. See `sys_unix`.
#[cfg(unix)]
pub use crate::sys_unix::{
    PeerCred, SIGHUP, SIGKILL, SIGSTOP, SIGTERM, child_events, egid, euid, ignore_sigpipe,
    kill_group, kill_tree, peer_closed, peer_cred, pty_size, raise_file_limit, recvmsg_cloexec,
    set_cloexec, set_send_buffer, set_umask, signal_pid, try_wait_pid, uid, wait_either,
    wait_readable, wait_to_write, write_nowait,
};

#[cfg(windows)]
pub use imp::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, DETACHED, descendants, kill_tree, process_rows,
    start_time_secs, usage,
};

/// What `atlas machine queue status --json` prints for signals that could not be read: the keys, each `null`.
#[cfg(test)]
pub(crate) fn assert_null_in_status(
    mem_available_pct: Option<u8>,
    level: Option<PressureLevel>,
    swap_used_bytes: Option<u64>,
) {
    let status = crate::heavy::Status {
        slots: 1,
        running: Vec::new(),
        queued: Vec::new(),
        load: None,
        mem_available_pct,
        pressure: crate::heavy::Pressure {
            level,
            swap_used_bytes,
            swap_growth_bytes_per_min: None,
        },
    };
    let json = serde_json::to_value(status).unwrap();
    for key in [
        "/load",
        "/mem_available_pct",
        "/pressure/level",
        "/pressure/swap_used_bytes",
        "/pressure/swap_growth_bytes_per_min",
    ] {
        assert_eq!(json.pointer(key), Some(&serde_json::Value::Null), "{key}");
    }
}

/// Give SIGPIPE back its Unix default, so a short-lived command piped into `head` ends quietly instead of panicking on
/// the closed pipe. Call before any thread is spawned or anything is written; a no-op on Windows.
pub fn default_sigpipe() {
    // SAFETY: no handler of ours is replaced, only the ignore Rust installs.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}
