use anyhow::Result;

pub mod affected;
pub mod agent;
pub(crate) mod agent_intro;
pub mod cache;
pub mod channel;
pub mod chat;
pub mod check;
pub mod clone;
pub mod computers;
pub mod config;
pub mod crash_fingerprint;
pub mod crew;
pub mod crew_spawn;
pub mod desktop;
#[cfg(unix)]
pub mod desktop_agent;
#[cfg(target_os = "linux")]
pub(crate) mod desktop_agent_linux;
pub mod desktop_capture;
pub mod desktop_debug;
#[cfg(target_os = "linux")]
pub(crate) mod desktop_linux;
#[cfg(windows)]
pub(crate) mod desktop_windows;
pub mod dev;
pub mod doctor;
pub(crate) mod doctor_bundle;
pub(crate) mod doctor_checks;
pub(crate) mod doctor_winpath;
pub mod down;
pub mod folder;
pub mod heavy;
mod heavy_detach;
pub mod hook;
pub mod hostd;
mod hostd_care;
pub(crate) mod hostd_login;
pub(crate) mod hostd_reconcile;
pub(crate) mod hostd_secrets;
pub mod init;
pub mod install;
pub mod land;
pub mod link;
pub mod machine;
pub mod mcp;
pub mod open;
pub mod proxy;
pub mod release;
pub(crate) mod run_cache;
mod say;
pub mod self_update;
pub mod setup;
pub mod share;
pub(crate) mod shellrc;
pub mod skills;
pub mod status;
pub mod term;
mod term_list;
mod term_refusal;
mod term_return;
mod term_run;
mod term_wait;
pub mod uninstall;
pub(crate) mod update_channel;
pub mod update_core;
pub(crate) mod update_pkg;
pub mod update_prompt;
pub mod url;
pub mod version;
pub mod work;
pub mod work_board;
pub mod wt;

/// Every top-level atlas subcommand implements this trait.
/// Parsing is handled by clap's derive macro on the args struct;
/// `run` receives the already-parsed, owned args.
#[allow(async_fn_in_trait)]
pub trait AtlasCommand {
    async fn run(self) -> Result<()>;
}

/// SIGTERM, the signal `atlas dev share --stop` and `atlas dev proxy stop` send, for a long-running command that must clean up
/// (its children, its state file) before it exits. Never on Windows, which ends the process without a signal.
pub(crate) async fn terminated() {
    #[cfg(unix)]
    {
        if let Ok(mut s) = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            s.recv().await;
            return;
        }
    }
    std::future::pending::<()>().await;
}
