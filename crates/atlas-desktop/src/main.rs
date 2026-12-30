//! Atlas Desktop: native client of the `atlas dev` runners.
// A release build is a GUI app on Windows: no console window next to it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod agent;
mod app_exit;
// Pure, tested decision code driven only by the AppKit side: unused outside macOS, still built so its tests run.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod agent_mode;
// `ssh` runs this very executable as its SSH_ASKPASS program (see the module doc): `main` answers before anything else.
mod askpass;
mod boot;
mod browser;
// Built only on the macOS WebKit hook (`browser_fail_mac`); kept everywhere so its test runs.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod browser_fail;
#[cfg(target_os = "linux")]
mod browser_fail_linux;
#[cfg(target_os = "macos")]
mod browser_fail_mac;
#[cfg(windows)]
mod browser_fail_win;
mod id_migrate;
// Pure decision code: macOS (AppKit monitor) drives the mac-keycode half, Windows (WebView2 accelerator hook) the
// DOM-code half, Linux neither. Each host leaves the other half unused; all of it is built so its tests run.
#[allow(dead_code)]
mod browser_keys;
#[cfg(target_os = "macos")]
mod browser_keys_mac;
#[cfg(windows)]
mod browser_keys_win;
mod capture;
mod clipboard_scope;
mod cmds;
mod commit_msg;
mod computers;
mod crash_card;
mod ctl;
#[cfg(debug_assertions)]
mod debug;
#[cfg(debug_assertions)]
mod debug_req;
mod dev_home;
mod diag;
#[cfg(target_os = "macos")]
mod display_mac;
mod dock;
#[cfg(target_os = "macos")]
mod dock_mac;
mod git;
mod git_branch;
mod github_app;
mod github_auth;
mod host;
mod hotkeys;
mod issue_search;
mod lifecycle;
#[cfg(any(target_os = "linux", test))]
mod linux_gfx;
mod live;
mod live_server;
mod menu;
mod menu_model;
mod run_marker;
// Pure, tested decision code driven only by the AppKit side: unused outside macOS, still built so its tests run.
mod crew;
mod crew_iroh;
mod crew_ssh;
mod loose_fs;
mod native_ui;
mod natives;
mod open_path;
mod pty_feed;
mod pty_stream;
mod registry;
mod remote;
mod scroll_inject;
mod shell_env;
#[cfg(any(windows, test))]
mod snap_hit;
#[cfg(windows)]
mod snap_win;
#[cfg(test)]
mod test_hostd;
// Capture: the pure, tested parts are driven only by the macOS side; elsewhere the commands answer "not available".
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod shots;
mod stderr_log;
#[cfg(target_os = "macos")]
mod swipe_clock;
// Pure, tested decision code driven only by the AppKit side: unused outside macOS, still built so its tests run.
mod speech;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod swipe_engine;
#[cfg(target_os = "macos")]
mod swipe_mac;
#[cfg(not(target_os = "macos"))]
#[path = "swipe_stub.rs"]
mod swipe_mac;
#[cfg(test)]
mod swipe_trace;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod term;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[path = "term_stub.rs"]
mod term;
mod tray;
mod updates;
mod voice;
// The ready watch runs everywhere; the reload/give-up decision only on Linux so far (#350).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod webview_guard;
#[cfg(windows)]
mod webview_win;
mod workspace;
mod worktree;
mod zoom;

use tauri::{AppHandle, Manager, WindowEvent};

/// The virtual display an agent instance lives on, and how its window gets there.
#[cfg(target_os = "macos")]
mod agent_display;

/// CGWindowID of a window (`screencapture -l`).
#[cfg(target_os = "macos")]
pub fn window_number<R: tauri::Runtime>(win: &tauri::Window<R>) -> Option<isize> {
    let ptr = win.ns_window().ok()?;
    // SAFETY: Tauri hands out the live NSWindow*; -windowNumber is a plain getter.
    let obj = unsafe { (ptr as *mut objc2::runtime::AnyObject).as_ref()? };
    Some(unsafe { objc2::msg_send![obj, windowNumber] })
}

#[cfg(not(target_os = "macos"))]
pub fn window_number<R: tauri::Runtime>(_: &tauri::Window<R>) -> Option<isize> {
    None
}

/// Show the main window. An agent instance (`agent_mode`) puts it on its private virtual display and shows it
/// WITHOUT activating the app: never on the user's monitors, never focus.
// The early `return` is the shape `agent_display`'s guard test checks; off macOS the agent branch is empty.
#[cfg_attr(not(target_os = "macos"), allow(clippy::needless_return))]
fn show_main(app: &AppHandle) {
    let Some(w) = app.get_window("main") else {
        return;
    };
    if agent_mode::Mode::current().focus_allowed() {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        #[cfg(windows)]
        webview_win::sync(app);
        return;
    }
    // Linux: the private headless display of the instance (`atlas_core::agent_display`); shown without focus, and
    // only after the environment is verified once more. macOS: the private virtual display.
    #[cfg(target_os = "linux")]
    match agent_mode::verify_display() {
        Ok(()) => {
            let _ = w.show();
        }
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas-agent: REFUSED to show the window: {e}");
            app_exit::exit(app, 3);
        }
    }
    #[cfg(target_os = "macos")]
    {
        // Watching first: whatever the placement below does or fails to do, the window cannot stay on his screen.
        agent_display::guard_user_displays(app);
        agent_display::park_and_show(app, &w);
    }
}

/// App IPC commands; debug builds append the bridge's commands.
macro_rules! handlers {
    ($($extra:tt)*) => {
        tauri::generate_handler![
            cmds::heavy_status,
            cmds::machine_report,
            cmds::machine_why,
            cmds::cache_clear,
            cmds::projects_list,
            cmds::hygiene_report,
            cmds::hygiene_fix,
            cmds::projects_add,
            cmds::system_ui_sounds,
            cmds::audio_output_available,
            cmds::locale_get,
            cmds::locale_set,
            cmds::format_document,
            cmds::live_resync,
            cmds::projects_remove,
            cmds::projects_pin,
            cmds::projects_set_identity,
            cmds::projects_discover,
            cmds::projects_discover_cancel,
            cmds::projects_relink,
            cmds::projects_tidy,
            cmds::projects_tidy_undo,
            cmds::projects_find_moved,
            cmds::project_init,
            cmds::project_save_config,
            open_path::open_pending,
            open_path::invite_links_pending,
            loose_fs::loose_stat,
            loose_fs::loose_read,
            loose_fs::loose_write,
            cmds::project_probe,
            cmds::project_promote,
            cmds::path_locate,
            cmds::project_init_preview,
            cmds::stack_start,
            cmds::stack_stop,
            cmds::service_cmd,
            cmds::action_run,
            cmds::project_config,
            cmds::setup_status,
            cmds::setup_run,
            cmds::config_read,
            cmds::config_schema,
            cmds::config_validate,
            cmds::config_write,
            boot::boot_mark,
            boot::app_ready,
            boot::app_loading,
            boot::theme_cache_write,
            boot::themes_user_read,
            diag::diag_frontend_error,
            crash_card::crash_card_pending,
            crash_card::crash_card_dismiss,
            issue_search::issue_search,
            cmds::open_in_editor,
            cmds::open_url,
            cmds::reveal,
            cmds::reveal_path,
            native_ui::pick_path,
            native_ui::save_path,
            native_ui::save_file,
            cmds::theme_unpack,
            cmds::theme_unpack_cleanup,
            cmds::theme_read_packed,
            updates::system_info,
            updates::cli_add_to_path,
            updates::latest_release,
            updates::update_channels,
            updates::update_channels_offline,
            updates::update_channel_get,
            updates::update_channel_set,
            updates::releases_between,
            updates::update_size,
            updates::update_all,
            updates::reinstall_app,
            updates::unlink,
            updates::relaunch,
            shell_env::shell_info,
            shell_env::shell_set,
            host::host_call,
            host::host_pty_list,
            pty_stream::pty_stream,
            pty_stream::pty_stream_ack,
            pty_stream::pty_stream_stop,
            host::host_status,
            host::host_silent,
            host::host_take_prompt,
            host::host_restart,
            host::host_postpone,
            host::host_restart_when_idle,
            host::host_restart_force,
            host::host_diagnostics,
            workspace::workspace_load,
            workspace::workspace_save,
            worktree::worktree_create,
            worktree::worktree_remove,
            worktree::worktree_auto_remove,
            worktree::git_refs,
            worktree::worktrees_import,
            worktree::worktree_stats,
            worktree::worktree_risk,
            git::git_diff,
            git::git_status,
            git::git_run,
            git::gh_identity,
            git::git_files,
            commit_msg::commit_msg_provider,
            commit_msg::commit_msg_generate,
            commit_msg::commit_msg_cancel,
            git_branch::git_branches,
            git_branch::git_switch,
            ctl::ctl_reply,
            remote::ssh_config_hosts,
            remote::ssh_status,
            remote::ssh_add,
            remote::ssh_remove,
            remote::ssh_test,
            remote::ssh_forward,
            remote::ssh_forwards,
            remote::projects_add_remote,
            crew::registry::crew_places,
            computers::computers_list,
            computers::computer_access,
            computers::computer_share,
            computers::computer_share_cancel,
            computers::computer_confirm,
            computers::computer_add,
            computers::computer_rename,
            computers::computer_remove,
            computers::computer_retry,
            computers::computer_revoke,
            computers::computer_folders,
            computers::projects_add_on,
            crew::registry::crew_servers_list,
            crew::registry::crew_servers_add,
            crew::registry::crew_servers_remove,
            crew::registry::crew_servers_set_admin,
            crew::registry::crew_servers_set_node,
            crew_iroh::crew_servers_join,
            crew_iroh::crew_code_kind,
            crew_iroh::crew_invite_preview,
            crew_iroh::crew_invite_join,
            crew_iroh::crew_servers_device,
            crew_iroh::crew_servers_take_removed,
            crew::install::crew_server_install,
            crew::install::crew_server_update,
            crew::install::crew_server_units,
            crew::browsers::crew_browsers_status,
            crew::browsers::crew_browsers_install,
            crew::install::crew_toolchain_sync,
            crew_ssh::ssh_key_resolve,
            crew::registry::ssh_hosts_list,
            crew_ssh::ssh_keygen,
            crew_ssh::ssh_connect_check,
            crew_ssh::ssh_authorize_key,
            crew::engines::crew_agent_check,
            crew::engines::crew_agent_install,
            crew::engines::crew_signin_argv,
            crew::probe::provider_probe,
            github_app::github_app_listen_start,
            github_app::github_app_listen_wait,
            github_app::github_app_listen_cancel,
            github_auth::project_git_info,
            menu::menu_sync,
            menu::menu_dump,
            zoom::zoom_set,
            lifecycle::app_quit,
            lifecycle::app_unsaved,
            lifecycle::app_quit_seen,
            live_server::live_open,
            live_server::live_touch,
            live_server::live_stop,
            browser::browser_open,
            browser::browser_bounds,
            browser::browser_park,
            browser::browser_list,
            browser::browser_hide_all,
            browser::browser_navigate,
            browser::browser_nav,
            browser::browser_close,
            browser::browser_eval,
            browser::browser_pick,
            browser::browser_focus,
            browser::browser_blur,
            natives::natives_hit,
            natives::natives_ground,
            browser::browser_pick_cancel,
            browser_keys::browser_set_keys,
            browser::window_region_png,
            capture::capture_cmd,
            term::term_open,
            term::term_capability,
            term::term_bounds,
            term::term_close,
            term::term_list,
            term::term_reload,
            term::term_stats,
            term::term_stats_reset,
            swipe_mac::swipe_zones,
            swipe_mac::swipe_zones_now,
            swipe_mac::swipe_scrollers_now,
            swipe_mac::swipe_abandon,
            swipe_mac::swipe_native,
            term::term_key,
            term::term_paste,
            term::term_paste_clipboard,
            term::term_paste_primary,
            term::term_text,
            term::term_wheel,
            scroll_inject::term_scroll_inject,
            term::term_copy,
            term::term_select_start,
            term::term_select_update,
            term::term_select_end,
            term::term_clear_selection,
            term::term_link_at,
            term::term_select_extend,
            term::term_select_scroll,
            term::term_pointer_state,
            term::term_select_output,
            term::term_mouse,
            term::term_mouse_captured,
            term::term_hover,
            term::term_search,
            term::term_search_clear,
            term::term_recolor,
            term::term_set_prefs,
            term::term_focus,
            term::term_preedit,
            term::term_jump_prompt,
            term::term_scroll_to,
            term::term_thumb,
            term::term_ride_drawn,
            term::term_select_all,
            term::term_clear,
            term::term_click_move,
            term::term_font,
            shell_env::settings_get,
            agent::registry::agent_list,
            agent::launch::agent_command,
            agent::status::agent_status_all,
            agent::mail::agent_names,
            agent::mail::agent_mail,
            agent::mail::agent_mail_send,
            agent::mail::agent_quiet,
            agent::mail::agent_quiet_set,
            agent::status::agent_integrations,
            agent::status::agent_pane_exited,
            agent::status::agent_bind,
            agent::sessions::agent_sessions,
            agent::sessions::listening_ports,
            agent::notify::agent_notify,
            agent::notify::set_badge,
            tray::tray_publish,
            tray::tray_snapshot,
            tray::tray_hide,
            tray::tray_resize,
            tray::tray_action,
            dock::dock_ready,
            dock::dock_show,
            dock::dock_publish,
            dock::dock_snapshot,
            dock::dock_prefs,
            dock::dock_prefs_set,
            dock::dock_toggle,
            dock::dock_menu,
            hotkeys::hotkey_check,
            dock::dock_resize,
            dock::dock_dragged,
            dock::dock_keys,
            dock::dock_send,
            dock::dock_open,
            dock::dock_take_attachments,
            shots::shots_prefs,
            shots::shots_presets,
            shots::shots_prefs_set,
            shots::shots_permission,
            shots::shots_permission_request,
            shots::shots_open_settings,
            shots::shots_open_shortcuts_settings,
            shots::shots_overlay_previous,
            shots::shots_timer_cycle,
            shots::shots_pick_folder,
            shots::shots_history,
            shots::shots_history_remove,
            shots::shots_history_reveal,
            shots::shots_history_open,
            shots::shots_overlay_init,
            shots::shots_overlay_commit,
            shots::shots_overlay_cancel,
            shots::shots_overlay_loupe,
            shots::shots_quick_hover,
            shots::quick::shots_quick_stack,
            shots::quick::shots_quick_text,
            shots::quick::shots_quick_action,
            shots::quick::shots_quick_drag,
            shots::pin::shots_pin_load,
            shots::pin::shots_pin_resize,
            shots::pin::shots_pin_keys,
            shots::pin::shots_pin_close,
            shots::shots_record_state,
            shots::record::shots_record_pause,
            shots::record::shots_record_resume,
            shots::record::shots_record_stop,
            shots::record::shots_record_cancel,
            shots::record::shots_gif_presets,
            shots::record::shots_gif_estimate,
            shots::record::shots_gif_export,
            shots::record::shots_gif_cancel,
            shots::record::shots_record_capabilities,
            voice::voice_access,
            voice::voice_open_settings,
            voice::voice_start,
            voice::voice_stop,
            voice::voice_cancel,
            voice::voice_read,
            speech::speech_available,
            speech::speech_speak,
            speech::speech_stop,
            shots::record::shots_record_save,
            shots::record::shots_record_discard,
            shots::editor::shots_editor_load,
            shots::editor::shots_editor_save,
            shots::editor::shots_editor_close,
            agent::send::agent_send,
            agent::send::agent_type,
            shell_env::settings_patch,
            #[cfg(windows)]
            snap_win::snap_max_rect,
            $($extra)*
        ]
    };
}

/// window-state restores the last position, which can belong to a monitor that is
/// no longer connected; the window then "opens" invisibly. Center it instead.
fn recenter_if_offscreen(win: &tauri::Window) {
    // An agent instance is parked on its virtual display by `show_main`; centering would move it onto the user's.
    if !agent_mode::Mode::current().focus_allowed() {
        return;
    }
    let (Ok(pos), Ok(size), Ok(monitors)) = (
        win.outer_position(),
        win.outer_size(),
        win.available_monitors(),
    ) else {
        return;
    };
    let rect = (pos.x, pos.y, size.width as i32, size.height as i32);
    let screens: Vec<_> = monitors
        .iter()
        .map(|m| {
            let (p, s) = (m.position(), m.size());
            (p.x, p.y, s.width as i32, s.height as i32)
        })
        .collect();
    if !visible_on_any(rect, &screens) {
        let _ = win.center();
    }
}

/// True when at least half of `win` (x, y, w, h), in each axis, lies on one of
/// `screens`. A thin strip on screen still reads as "the app did not open".
fn visible_on_any(win: (i32, i32, i32, i32), screens: &[(i32, i32, i32, i32)]) -> bool {
    screens.iter().any(|&(sx, sy, sw, sh)| {
        let w = (win.0 + win.2).min(sx + sw) - win.0.max(sx);
        let h = (win.1 + win.3).min(sy + sh) - win.1.max(sy);
        w * 2 >= win.2 && h * 2 >= win.3
    })
}

/// Whether the main window is see-through. macOS shows vibrancy through it (behind the sidebar). On Linux the page paints
/// an opaque backdrop (`html.opaque-window`), so an alpha window gives WebKitGTK and the compositor per-frame alpha
/// blending of the whole window for nothing (same mechanism as tauri-apps/tauri#15471; the Linux cost is inferred, not
/// measured), EXCEPT when the native terminal is on: it is a Wayland subsurface BELOW the page and shows through a hole
/// the page cuts over its slot, so the window must have an alpha channel. That is the opt-in `gpuTerminal` setting on
/// a Wayland session (`term::window_wanted`), decided here, before any page exists.
fn window_transparent(configured: bool) -> bool {
    #[cfg(target_os = "linux")]
    let native_terminal = {
        let wanted = term::window_wanted();
        term::set_window_clear(wanted);
        wanted
    };
    #[cfg(not(target_os = "linux"))]
    let native_terminal = false;
    transparent_on(configured, std::env::consts::OS, native_terminal)
}

/// [`window_transparent`] for an explicit OS name (`std::env::consts::OS`), so every platform's answer is testable.
fn transparent_on(configured: bool, os: &str, native_terminal: bool) -> bool {
    if os == "linux" {
        native_terminal
    } else {
        configured
    }
}

/// What window-state saves and restores. Not VISIBLE: showing is `boot`'s call (first frame). Not DECORATIONS:
/// the frame belongs to the platform config (`decorations: false` on Windows, drawn by `WindowControls`); a
/// `.window-state.json` written while an older build had native decorations restored `"decorated": true` and
/// gave Windows users two title bars (native caption above the page's own min/max/close).
/// An agent instance restores nothing: `park_and_show` places its window, and restoring `maximized` orders the
/// hidden window in, on the user's screen, before that (a restarted instance is the first to have a saved state).
fn window_state_flags(agent: bool) -> tauri_plugin_window_state::StateFlags {
    use tauri_plugin_window_state::StateFlags;
    if agent {
        return StateFlags::empty();
    }
    StateFlags::all() - StateFlags::VISIBLE - StateFlags::DECORATIONS
}

/// First launch (nothing saved yet): open maximized when the configured size (logical px) does not fit the
/// monitor's work area. 1280×820 on a 1920×1080 screen at 150% (1280×688 work area) or a 1366×768 laptop hung
/// past the taskbar and the screen edge on every first launch (Windows user report, 1.5.0-alpha.24).
#[cfg(any(windows, test))]
fn should_maximize_first(size: (f64, f64), work: (f64, f64)) -> bool {
    size.0 > work.0 || size.1 > work.1
}

/// Windows, the user's own app only: maximize a window that has no saved state and does not fit its monitor.
/// Never in an agent instance (its window must stay where `agent_display` puts it) and never on macOS, where a
/// maximize orders the hidden window in before `boot` decides to show it.
#[cfg(windows)]
fn fit_first_launch(app: &tauri::App, win: &tauri::WebviewWindow, size: (f64, f64)) {
    if !agent_mode::Mode::current().focus_allowed() {
        return;
    }
    let saved = app
        .path()
        .app_config_dir()
        .is_ok_and(|d| d.join(".window-state.json").exists());
    if saved {
        return;
    }
    let Ok(Some(m)) = win.current_monitor().or_else(|_| win.primary_monitor()) else {
        return;
    };
    let scale = m.scale_factor();
    let area = m.work_area().size;
    let work = (
        f64::from(area.width) / scale,
        f64::from(area.height) / scale,
    );
    if should_maximize_first(size, work) {
        let _ = win.maximize();
    }
}

/// The main window from `tauri.conf.json` (`create: false`), built here so it can start hidden
/// with the cached theme already on `<html>` and in the native appearance. `boot::app_ready`
/// (first real frame) or `boot`'s deadline shows it; window-state restores size/position/maximized
/// while it is still hidden, so it never visibly moves or resizes.
fn create_main_window(app: &tauri::App) -> tauri::Result<()> {
    let cache = boot::load_cache();
    let cfg = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .ok_or_else(|| tauri::Error::WindowNotFound)?;
    let (theme, script) = boot::window_boot(cache.as_ref());
    // The app's own page only: the browser tabs are separate webviews and never get the clipboard (#740).
    let mut builder =
        clipboard_scope::own_page(tauri::WebviewWindowBuilder::from_config(app.handle(), cfg)?);
    match agent_mode::current_store() {
        agent_mode::Store::Default => {}
        agent_mode::Store::Isolated(id) => builder = builder.data_store_identifier(id),
        agent_mode::Store::Ephemeral => builder = builder.incognito(true),
    }
    #[cfg(windows)]
    {
        builder = builder.additional_browser_args(webview_win::args());
    }
    let win = builder
        .transparent(window_transparent(cfg.transparent))
        .visible(false)
        .theme(theme)
        .initialization_script(script)
        .build()?;
    #[cfg(windows)]
    fit_first_launch(app, &win, (cfg.width, cfg.height));
    // Edge's F5 / Ctrl+R / Ctrl+F … must never reload the app or open browser UI (keydown still reaches the page).
    #[cfg(windows)]
    webview_win::no_accelerators(&win);
    boot::mark("window:created");
    boot::arm_deadline(app.handle());
    drop(win);
    Ok(())
}

/// Windows: a relaunch after an update (`updates::relaunch`) starts us while the old process is
/// still exiting; wait for it so the control socket and the window state are free.
#[cfg(windows)]
fn wait_for_predecessor() {
    let Some(pid) = std::env::var("ATLAS_RELAUNCH_WAIT_PID")
        .ok()
        .and_then(|p| p.parse::<u32>().ok())
    else {
        return;
    };
    for _ in 0..100 {
        if !atlas_core::sys::pid_alive(pid) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn main() {
    // Started by `ssh` to ask for the account password of "Add a crew server" (#517): fetch it, print it, exit.
    // Before the window, the logs and the predecessor wait: it must be instant and must touch nothing.
    if let Some(code) = askpass::run_if_helper() {
        #[allow(
            clippy::disallowed_methods,
            reason = "the ssh askpass helper: no window, no display, nothing to destroy"
        )]
        std::process::exit(code);
    }
    // Started by launchd to keep hostd running, as this executable so that the terminals keep what macOS allowed Atlas
    // (`atlas_host::service`). Nothing of the app starts: no window, no Dock icon, no control socket.
    if let Some(code) = atlas_host::service::hostd::supervise_if_asked() {
        #[allow(
            clippy::disallowed_methods,
            reason = "the hostd supervisor: no window, no display, nothing to destroy"
        )]
        std::process::exit(code);
    }
    // Before the logs, the window, the tray, the control socket and the registry: none of them may touch a HOME this
    // build was not given.
    if let Some(why) = dev_home::refusal() {
        eprintln!("{why}");
        #[allow(
            clippy::disallowed_methods,
            reason = "refused before anything started: nothing to destroy"
        )]
        std::process::exit(3);
    }
    #[cfg(windows)]
    wait_for_predecessor();
    // First, so GTK/WebKit messages printed while starting (and by every web process) are kept.
    stderr_log::install();
    diag::install_panic_hook();
    run_marker::start();
    // Linux agent instance: before anything touches a display, the environment must point at its own private one.
    #[cfg(target_os = "linux")]
    if agent_mode::Mode::current() == agent_mode::Mode::Agent
        && let Err(e) = agent_mode::verify_display()
    {
        // i18n-ignore: log
        eprintln!("atlas-agent: REFUSED to show the window: {e}");
        #[allow(
            clippy::disallowed_methods,
            reason = "Linux agent instance refused before any display work: nothing to destroy"
        )]
        std::process::exit(3);
    }
    #[cfg(target_os = "linux")]
    linux_gfx::log_startup();
    boot::start();
    boot::mark("main");
    shell_env::start();
    boot::mark("shell_env:started");
    let builder = tauri::Builder::default();
    // Windows/Linux: a second launch (Start menu, taskbar, `atlas desktop`) focuses the running app instead of
    // starting another one with its own WebView2 tree (~600 MB) racing for the control socket. Registered first,
    // as the plugin requires. macOS: LaunchServices already keeps one instance per bundle id. Never in an agent
    // instance: it runs beside the user's app, which would otherwise absorb its launch and raise his window (#281).
    #[cfg(not(target_os = "macos"))]
    let builder = if agent_mode::Mode::current().single_instance() {
        builder.plugin(tauri_plugin_single_instance::init(|app, argv, cwd| {
            // The launch that handed off exits 0 without a word; this line is where it shows.
            diag::log(&format!(
                "single-instance: another launch handed off {argv:?}; showing this window"
            ));
            open_path::open(
                app,
                open_path::paths_from_argv(&argv, std::path::Path::new(&cwd)),
            );
            open_path::open_links(app, open_path::links_from_argv(&argv));
            show_main(app)
        }))
    } else {
        builder
    };
    let builder = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_denylist(&[
                    tray::LABEL,
                    dock::LABEL,
                    "shots-quick",
                    "shots-hud",
                    "shots-editor",
                    "shots-keys",
                ])
                // Pins are `shots-pin-<n>`: any number of them, so the exact-label denylist cannot name them.
                .with_filter(|label| !shots::surface::is_pin_label(label))
                .with_state_flags(window_state_flags(
                    !agent_mode::Mode::current().focus_allowed(),
                ))
                .build(),
        )
        .setup(|app| {
            boot::mark("setup:begin");
            // An agent instance is invisible to the user: no Dock icon, never frontmost (agent_mode.rs).
            #[cfg(target_os = "macos")]
            app.set_activation_policy(match agent_mode::Mode::current().policy() {
                agent_mode::Policy::Regular => tauri::ActivationPolicy::Regular,
                agent_mode::Policy::Prohibited => tauri::ActivationPolicy::Prohibited,
            });
            // First: WebKit's WebContent process spawns while the rest of setup runs. Nothing can
            // reach managed state before `setup` returns (the page's scripts need the event loop).
            create_main_window(app)?;
            #[cfg(windows)]
            run_marker::watch_session_end(app);
            // Before the page can die: a dead web process must reload or say so, never a blank window.
            webview_guard::install(app);
            let handle = app.handle().clone();
            app.manage(menu::Items::default());
            app.manage(crash_card::CrashCard::new());
            // Only macOS has a native menu bar (at the top of the screen). Windows and Linux have no native frame
            // (tauri.{windows,linux}.conf.json): the page draws one title row, owns every key there (lib/menu.ts
            // gives no accelerators off macOS) and the palette lists every command (#269).
            #[cfg(target_os = "macos")]
            app.set_menu(menu::build(&handle)?)?;
            app.manage(live::LiveHub::new(&handle));
            app.manage(cmds::Discovery::default());
            let servers = std::sync::Arc::new(live_server::LiveServers::default());
            servers.start_reaper();
            app.manage(servers);
            app.manage(std::sync::Arc::new(host::HostHub::default()));
            host::start(&handle);
            app.manage(commit_msg::Runs::default());
            app.manage(std::sync::Arc::new(capture::Capture::default()));
            app.manage(std::sync::Arc::new(ctl::Ctl::default()));
            app.manage(agent::send::Sends::default());
            app.manage(open_path::Pending::default());
            app.manage(open_path::Links::default());
            app.manage(voice::Voice::new(&handle));
            app.manage(speech::Speech::new(&handle));
            // `atlas-desktop <path>` on a cold start: the page opens it once its stores are loaded.
            open_path::open(
                &handle,
                open_path::paths_from_argv(
                    &std::env::args().collect::<Vec<_>>(),
                    &std::env::current_dir().unwrap_or_default(),
                ),
            );
            // The same for an invite link (`atlas://crew/join?...`): the page shows the join sheet.
            open_path::open_links(
                &handle,
                open_path::links_from_argv(&std::env::args().collect::<Vec<_>>()),
            );
            ctl::start(&handle);
            app.manage(std::sync::Arc::new(remote::Remotes::default()));
            remote::start(&handle);
            crew_iroh::start(&handle);
            computers::start(&handle);

            #[cfg(target_os = "macos")]
            swipe_mac::install(&handle);
            // Wake from sleep / display changes rebuild every GPU terminal's surface (#104).
            term::install_system_observers();
            #[cfg(target_os = "macos")]
            browser_keys_mac::install(&handle);
            #[cfg(target_os = "macos")]
            natives::install(&handle);
            #[cfg(target_os = "macos")]
            if let Some(win) = app.get_window("main") {
                use window_vibrancy::{
                    NSVisualEffectMaterial, NSVisualEffectState, apply_vibrancy,
                };
                let _ = apply_vibrancy(
                    &win,
                    NSVisualEffectMaterial::Sidebar,
                    Some(NSVisualEffectState::FollowsWindowActiveState),
                    Some(12.0),
                );
            }

            if agent_mode::Mode::current().tray_allowed() {
                tray::start(&handle)?;
            }
            dock::start(&handle)?;
            shots::start(&handle);
            boot::mark("setup:end");
            Ok(())
        })
        .on_page_load(|wv, p| {
            if wv.label() == "main" {
                lifecycle::page_loaded();
                boot::mark(&format!("page:{:?}", p.event()));
            }
        })
        .on_menu_event(|app, ev| menu::on_event(app, ev.id().as_ref()))
        .on_window_event(|win, ev| match ev {
            // Closing hides while the tray can bring the window back; stacks keep running in their runners.
            // ⌘Q / the tray's Quit exit. With no tray host (Linux without an AppIndicator host) there is no way
            // back to a hidden window, so closing the main window quits (lifecycle.rs).
            WindowEvent::CloseRequested { api, .. } => {
                if win.label() != "main"
                    || lifecycle::close(tray::reachable(win.app_handle())) == lifecycle::Close::Hide
                {
                    api.prevent_close();
                    let _ = win.hide();
                    #[cfg(windows)]
                    webview_win::sync(win.app_handle());
                } else if lifecycle::held_for_unsaved(win.app_handle(), "quit", false) {
                    api.prevent_close();
                }
            }
            // Dictation gives the microphone back the moment the window is no longer the one in front.
            WindowEvent::Focused(false) if win.label() == "main" => {
                voice::release_in_background(win.app_handle());
            }
            // Minimize and restore arrive as a resize (0x0 while minimized).
            #[cfg(windows)]
            WindowEvent::Resized(_) if win.label() == "main" => webview_win::sync(win.app_handle()),
            // window-state's restored position lands as the first move, after setup
            // and Ready; check it once there.
            WindowEvent::Moved(_) if win.label() == "main" => {
                static CHECKED: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !CHECKED.swap(true, std::sync::atomic::Ordering::Relaxed)
                    && let Some(w) = win.app_handle().get_window(win.label())
                {
                    recenter_if_offscreen(&w);
                }
            }
            _ => {}
        });
    // Debug builds (`desktop:dev`, `atlas link --desktop`) get the agent bridge;
    // release builds never contain it.
    #[cfg(debug_assertions)]
    let builder = builder.plugin(debug::plugin()).invoke_handler(handlers!(
        debug::debug_log,
        debug::debug_reply,
        debug::gesture_replay_samples,
        shots::shots_debug_start,
        #[cfg(target_os = "macos")]
        shots::shots_debug_freeze,
        #[cfg(target_os = "macos")]
        shots::shots_debug_activation,
        shots::perf::shots_perf,
    ));
    #[cfg(not(debug_assertions))]
    let builder = builder.invoke_handler(handlers!());
    boot::mark("builder:configured");
    #[allow(
        clippy::disallowed_methods,
        reason = "the macro's own `process::exit` on an unreadable bundled config, before any window or display exists"
    )]
    let ctx = tauri::generate_context!();
    boot::mark("context:generated");
    id_migrate::run(&ctx.config().identifier);
    builder
        .build(ctx)
        .expect("error while building Atlas")
        .run(|app, ev| {
            if matches!(ev, tauri::RunEvent::Ready) {
                boot::mark("ready");
            }
            // Dock icon click with the window hidden.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = ev {
                show_main(app);
            }
            // Finder "Open With" and a file dropped on the Dock icon (`bundle.fileAssociations` in tauri.conf.json): the
            // page opens it the way `atlas <path>` does (a loose text file goes to the light editor).
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &ev {
                open_path::open(app, open_path::paths_from_urls(urls));
                open_path::open_links(app, open_path::links_from_urls(urls));
            }
            // An exit the user did not ask for (the last window going away) is held while the tray can reopen the
            // app; an explicit `exit(code)` (tray Quit, ⌘Q, the updater's restart) always goes through.
            if let tauri::RunEvent::ExitRequested { code, api, .. } = &ev
                && lifecycle::exit(*code, tray::reachable(app)) == lifecycle::Exit::Prevent
            {
                api.prevent_exit();
            }
            // Quitting with "restart when idle" armed and no terminal left: end the old host now.
            if matches!(ev, tauri::RunEvent::Exit) {
                host::on_exit(app);
                workspace::finish_save();
                run_marker::finish();
                // An agent instance's virtual display is destroyed here, before the process ends by whichever
                // route got us here (`app.exit` ends in `process::exit`, which never drops a static).
                #[cfg(target_os = "macos")]
                agent_display::destroy();
            }
        });
}
#[cfg(test)]
mod window_tests {
    use super::{transparent_on, visible_on_any, window_state_flags};
    use tauri_plugin_window_state::StateFlags;

    // Windows user report (1.5.0-alpha.24): 1280×820 opened past the taskbar on a 1280×688 work area.
    #[test]
    fn a_first_window_that_does_not_fit_its_monitor_opens_maximized() {
        use super::should_maximize_first;
        assert!(should_maximize_first((1280.0, 820.0), (1280.0, 688.0)));
        assert!(should_maximize_first((1280.0, 820.0), (1366.0, 728.0)));
        assert!(!should_maximize_first((1280.0, 820.0), (1920.0, 1040.0)));
        assert!(
            !should_maximize_first((1280.0, 820.0), (1280.0, 820.0)),
            "an exact fit stays a window"
        );
    }

    // Incident (1.5.0-alpha.24, Windows): two title bars. `.window-state.json` from an older build kept
    // `"decorated": true` and the plugin put the native caption back over the page's own WindowControls.
    #[test]
    fn window_state_never_restores_the_frame_or_visibility() {
        let f = window_state_flags(false);
        assert!(
            !f.contains(StateFlags::DECORATIONS),
            "the frame is the platform config's"
        );
        assert!(!f.contains(StateFlags::VISIBLE), "showing is boot's call");
        assert!(f.contains(StateFlags::SIZE | StateFlags::POSITION | StateFlags::MAXIMIZED));
    }

    // #1439: the first restarted agent instance maximized its hidden window before it was parked off screen.
    #[test]
    fn an_agent_instance_restores_no_window_state() {
        assert!(window_state_flags(true).is_empty());
    }

    // Incident (2026-10-26, Arch: lag and ghost frames): `tauri.conf.json` makes the main window transparent for the
    // macOS vibrancy, and the Linux build inherited it although its page is opaque.
    #[test]
    fn the_main_window_is_transparent_only_where_something_shows_through() {
        assert!(
            !transparent_on(true, "linux", false),
            "Linux: opaque page, no vibrancy"
        );
        assert!(
            transparent_on(false, "linux", true),
            "Linux with the native terminal: it shows through a hole in the page"
        );
        assert!(
            transparent_on(true, "macos", false),
            "macOS: vibrancy shows through"
        );
        assert!(
            transparent_on(true, "windows", false),
            "Windows keeps what it had"
        );
        for os in ["linux", "macos", "windows"] {
            assert!(
                !transparent_on(false, os, false),
                "never transparent when not configured"
            );
        }
        for os in ["macos", "windows"] {
            assert!(
                !transparent_on(false, os, true),
                "the Linux terminal's window rule is Linux's only"
            );
        }
    }

    const LAPTOP: (i32, i32, i32, i32) = (0, 0, 3024, 1964);

    #[test]
    fn window_on_disconnected_external_monitor_is_offscreen() {
        assert!(!visible_on_any((-2592, -208, 2294, 1374), &[LAPTOP]));
    }

    #[test]
    fn window_mostly_on_screen_is_kept_and_a_strip_is_not() {
        assert!(visible_on_any((0, 60, 2560, 1640), &[LAPTOP]));
        assert!(
            visible_on_any((2300, 1000, 1352, 848), &[LAPTOP]),
            "half on screen"
        );
        assert!(
            !visible_on_any((-2480, 60, 2704, 1696), &[LAPTOP]),
            "224px strip: what the app showed after unplugging the monitor"
        );
    }

    #[test]
    fn window_on_a_connected_second_monitor_is_kept() {
        let external = (-2560, -200, 2560, 1440);
        assert!(visible_on_any(
            (-2592, -208, 2294, 1374),
            &[LAPTOP, external]
        ));
    }
}

/// Every `term::` command registered here must exist in `term_stub.rs` too, or only the Linux build
/// fails (CI broke this way on the 1.5.0-alpha.6 commit). Reads both sources, so it runs on macOS.
#[cfg(test)]
mod term_stub_tests {
    #[test]
    fn every_registered_term_command_has_a_linux_stub() {
        let main = include_str!("main.rs");
        let stub = include_str!("term_stub.rs");
        let missing: Vec<&str> = main
            .split(|c: char| !(c.is_alphanumeric() || c == '_' || c == ':'))
            .filter_map(|w| w.strip_prefix("term::"))
            .filter(|n| n.starts_with("term_"))
            .filter(|n| !stub.contains(&format!("    {n},")))
            .collect();
        assert!(missing.is_empty(), "add to term_stub.rs: {missing:?}");
    }
}
