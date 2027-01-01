//! `atlas hostd` end-to-end: real binary, isolated `ATLAS_HOSTD_DIR`.

// Unix scripts (sh -c) and Unix-only live upgrade; Windows has hostd_windows.rs.
#![cfg(unix)]

mod agents;
#[cfg(target_os = "macos")]
mod awake;
mod budgets;
mod care;
mod chat;
mod chat_acp;
mod chat_keeper;
mod cli;
mod common;
mod crew;
mod crew_keeper;
mod crew_upgrade;
mod devenv;
mod helpers_real;
mod idle;
mod keeper;
mod keeper_faults;
#[cfg(unix)]
mod keeper_lines;
mod lab;
mod mail;
mod new_login;
mod phone_rig;
mod pty;
mod restart_keeps;
#[cfg(target_os = "macos")]
mod service;
mod term_return;
mod term_send;
mod upgrade;

#[ctor::ctor(unsafe)]
fn suite() {
    // SAFETY: before `main`, this is the only thread.
    unsafe { atlas_core::agents::run_suite_as_a_person() };
}
