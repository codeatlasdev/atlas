//! Startup: the pre-paint theme and the "show the window when the first frame is real" gate.
//!
//! The frontend theme engine stays the single source of truth. Whenever it applies a theme it
//! persists the result with `theme_cache_write` (`~/.atlas/desktop/theme-cache.json`: the exact CSS
//! variables it set, the scheme and the surface colors). At launch this module reads that file
//! *before* the webview exists and
//!
//! - injects it as an initialization script, so `<html>` carries the user's variables, `.dark` and
//!   `color-scheme` before the first style computation: no default-theme frame, ever;
//! - pins the native window appearance (vibrancy material) to the cached theme at creation, unless the scheme is
//!   `system`.
//!
//! The window is created hidden and shown by `app_ready` (the frontend, after its first real
//! frame) or by a hard timeout, whichever comes first.
//!
//! `ATLAS_BOOT_TRACE=<file>` additionally appends `<ms since process start> <mark>` lines (Rust
//! marks here, frontend marks through `boot_mark`); unset = no-ops.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;

/// The hidden window is shown this long after creation at the latest, ready or not: a stuck
/// frontend must not read as "the app did not open". Creation to ready takes ~380 ms on an M-class
/// Mac (WebContent spawn, page load, three IPCs), so a shorter net would fire on every normal
/// launch and show a half-built window; 1 s is only ever reached when something is wrong.
const SHOW_DEADLINE: Duration = Duration::from_millis(1000);

static T0: LazyLock<Instant> = LazyLock::new(Instant::now);
static TRACE: LazyLock<Option<String>> = LazyLock::new(|| std::env::var("ATLAS_BOOT_TRACE").ok());
static SHOWN: AtomicBool = AtomicBool::new(false);

/// Call first thing in `main` so `T0` is the process start.
pub fn start() {
    LazyLock::force(&T0);
}

pub fn enabled() -> bool {
    TRACE.is_some()
}

pub fn mark(name: &str) {
    let Some(path) = TRACE.as_deref() else {
        return;
    };
    append_mark(Path::new(path), T0.elapsed().as_secs_f64() * 1000.0, name);
}

fn append_mark(path: &Path, ms: f64, name: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        // One `write` for the whole line: `writeln!` on a `File` writes each piece separately, and marks come from several
        // threads (#591). An `O_APPEND` write of one buffer lands whole.
        let _ = f.write_all(format!("{ms:.1} {name}\n").as_bytes());
    }
}

#[tauri::command]
pub fn boot_mark(name: String) {
    mark(&format!("js:{name}"));
}

// ---------- theme cache ----------

/// What the frontend theme engine applied last (see `lib/theme/cache.ts`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ThemeCache {
    /// Theme name, mirrored to `data-atlas-theme`.
    #[serde(default)]
    pub name: String,
    /// The kit's stored scheme preference: `dark`, `light` or `system`.
    #[serde(default = "system")]
    pub scheme: String,
    /// Whether that theme is dark (decides `.dark`/`color-scheme` for `system`, too).
    #[serde(default = "yes")]
    pub dark: bool,
    /// `--css-var` → value, exactly what `cssVars()` produced.
    #[serde(default)]
    pub vars: std::collections::BTreeMap<String, String>,
}

fn system() -> String {
    "system".into()
}

fn yes() -> bool {
    true
}

fn cache_path() -> Option<PathBuf> {
    dirs::home_dir().map(|h| h.join(".atlas/desktop/theme-cache.json"))
}

pub fn load_cache() -> Option<ThemeCache> {
    let text = std::fs::read_to_string(cache_path()?).ok()?;
    let c: ThemeCache = serde_json::from_str(&text).ok()?;
    (!c.vars.is_empty()).then_some(c)
}

#[tauri::command]
pub fn theme_cache_write(cache: ThemeCache) -> Result<(), String> {
    let p = cache_path().ok_or("cannot locate home directory")?;
    if load_cache().as_ref() == Some(&cache) {
        return Ok(());
    }
    let text = serde_json::to_string(&cache).map_err(|e| e.to_string())?;
    crate::registry::write_atomic(&p, &text)
}

/// Script run in the document before any page script: the cached theme on `<html>`, and the
/// flag that turns on frontend trace marks. A stale cache only costs a one-frame difference that
/// `themes.init()` corrects before the window is shown.
pub fn init_script(cache: Option<&ThemeCache>) -> String {
    let mut js = String::new();
    if enabled() {
        js.push_str("window.__ATLAS_BOOT__=true;");
        js.push_str(&bench_script(std::env::var_os("ATLAS_BENCH_PROJECTS")));
    }
    // Linux tiling WM (Hyprland, Sway, i3): the page draws its title row without caption buttons (#269).
    #[cfg(target_os = "linux")]
    if crate::linux_gfx::is_tiling(|k| std::env::var(k).ok()) {
        js.push_str("window.__ATLAS_TILING__=true;");
    }
    if let Some(c) = cache {
        let vars = serde_json::to_string(&c.vars).unwrap_or_else(|_| "{}".into());
        let name = serde_json::to_string(&c.name).unwrap_or_else(|_| "\"\"".into());
        let scheme = serde_json::to_string(&c.scheme).unwrap_or_else(|_| "\"system\"".into());
        // WebView2 (Windows) runs this before the document has its <html> element (WKWebView already has
        // it): apply as soon as it exists rather than throwing on a null `documentElement`.
        js.push_str(&format!(
            "(function(){{function a(){{var h=document.documentElement;if(!h)return false;\
             var v={vars},s=h.style,k;\
             for(k in v)s.setProperty(k,v[k]);\
             h.dataset.atlasTheme={name};\
             h.classList.toggle('dark',{dark});\
             s.colorScheme={scheme_css};\
             try{{localStorage.setItem('ca-scheme',JSON.stringify({scheme}))}}catch(e){{}}\
             return true}}\
             if(!a()){{var o=new MutationObserver(function(){{if(a())o.disconnect()}});\
             o.observe(document,{{childList:true}})}}}})();",
            dark = c.dark,
            scheme_css = if c.dark { "'dark'" } else { "'light'" },
        ));
    }
    js
}

/// The folders the start bench wants opened to time the views (`scripts/linux-startup-bench.ts`), as the page's
/// `__ATLAS_BENCH__`. Only ever part of a traced boot.
fn bench_script(dirs: Option<std::ffi::OsString>) -> String {
    let Some(dirs) = dirs.filter(|d| !d.is_empty()) else {
        return String::new();
    };
    let dirs: Vec<String> = std::env::split_paths(&dirs)
        .map(|d| d.to_string_lossy().into_owned())
        .collect();
    let list = serde_json::to_string(&dirs).unwrap_or_else(|_| "[]".into());
    format!("window.__ATLAS_BENCH__={list};")
}

/// Window appearance (and so the native material) for the cached theme: under a fixed scheme, the applied theme's
/// own. `None` (follow macOS) without a cache and under `system`: the pin is app-wide and `prefers-color-scheme`
/// reads it, so a pinned `system` window would resolve yesterday's appearance for good.
pub fn window_theme(cache: Option<&ThemeCache>) -> Option<tauri::Theme> {
    cache.filter(|c| c.scheme != "system").map(|c| {
        if c.dark {
            tauri::Theme::Dark
        } else {
            tauri::Theme::Light
        }
    })
}

/// Everything a window needs to be born in the app's theme: the native appearance and the init script. The main window
/// and the menu-bar popover share it, so neither starts on the kit's defaults.
pub fn window_boot(cache: Option<&ThemeCache>) -> (Option<tauri::Theme>, String) {
    (window_theme(cache), init_script(cache))
}

/// A user theme file as read from disk.
#[derive(Serialize)]
pub struct ThemeFile {
    pub file: String,
    /// File text, or the reason it could not be read.
    #[serde(flatten)]
    pub content: ThemeFileContent,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ThemeFileContent {
    Text(String),
    Error(String),
}

/// Theme files are small; a larger one is a mistake, not a theme.
const MAX_THEME_BYTES: u64 = 2_000_000;

/// `*.json` of the fixed user theme dirs (`~/.atlas/desktop/themes`, then `~/.atlas/themes`).
/// Plain local reads: theme loading must not wait for the terminal host to connect. The webview
/// supplies no path, so this cannot be pointed at other files.
#[tauri::command]
pub fn themes_user_read() -> Vec<ThemeFile> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for dir in [".atlas/desktop/themes", ".atlas/themes"] {
        let Ok(entries) = std::fs::read_dir(home.join(dir)) else {
            continue;
        };
        let mut paths: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json") && p.is_file())
            .collect();
        paths.sort();
        for p in paths {
            let content = match std::fs::metadata(&p) {
                Ok(m) if m.len() > MAX_THEME_BYTES => {
                    ThemeFileContent::Error(format!("larger than {MAX_THEME_BYTES} bytes"))
                }
                _ => match std::fs::read_to_string(&p) {
                    Ok(t) => ThemeFileContent::Text(t),
                    Err(e) => ThemeFileContent::Error(e.to_string()),
                },
            };
            out.push(ThemeFile {
                file: p.to_string_lossy().into_owned(),
                content,
            });
        }
    }
    out
}

// ---------- show gate ----------

fn show_now(app: &AppHandle, why: &str) {
    if SHOWN.swap(true, Ordering::SeqCst) {
        return;
    }
    mark(&format!("show:{why}"));
    let app = app.clone();
    let a = app.clone();
    let _ = app.run_on_main_thread(move || crate::show_main(&a));
    // Off the critical path, and off the event loop: the tray popover is a second webview, and on Windows building a
    // WebView2 inside a `run_on_main_thread` closure never completes (no popover ever existed in 1.5.0-alpha.24).
    if crate::tray::builds_popover_after_launch(std::env::consts::OS) {
        tauri::async_runtime::spawn(async move { crate::tray::ensure_popover(&app) });
    }
}

/// The frontend painted its first real frame.
///
/// `async` is load-bearing on Windows: a sync command runs ON the main thread, so `run_on_main_thread` in
/// [`show_now`] ran inline and built the tray popover's WebView2 inside the IPC handler. WebView2 creation
/// waits on a callback that this very handler blocks, so the call never returned, and from then on every
/// `invoke` and every chunk fetch of the page queued behind it: Settings and every lazy dialog never opened,
/// buttons did nothing, while the window kept painting (1.5.0-alpha.24). From the async runtime the closure
/// is queued to the event loop instead.
#[tauri::command]
pub async fn app_ready(app: AppHandle) {
    crate::webview_guard::mark_ready();
    show_now(&app, "ready");
}

/// The page runs but is not ready yet: the "page did not start" alert waits.
#[tauri::command]
pub async fn app_loading() {
    crate::webview_guard::note_alive();
}

/// Arm the hard deadline for the hidden main window.
pub fn arm_deadline(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SHOW_DEADLINE).await;
        show_now(&app, "deadline");
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache(scheme: &str, dark: bool) -> ThemeCache {
        ThemeCache {
            name: "Atlas Dark".into(),
            scheme: scheme.into(),
            dark,
            vars: [("--ca-surface-base".to_string(), "#131c2b".to_string())].into(),
        }
    }

    #[test]
    fn init_script_replays_the_cached_theme_before_paint() {
        let js = init_script(Some(&cache("dark", true)));
        assert!(js.contains(r##"{"--ca-surface-base":"#131c2b"}"##));
        assert!(js.contains("classList.toggle('dark',true)"));
        assert!(js.contains("colorScheme='dark'"));
        assert!(js.contains(r#"dataset.atlasTheme="Atlas Dark""#));
        // The kit reads its scheme from localStorage: it must agree with the cache.
        assert!(js.contains(r#"JSON.stringify("dark")"#));
    }

    // Incident (v1.5.0-alpha.7): the menu-bar popover was pure black. Only the main window was built with the cached
    // theme on <html>; the popover started on the kit's defaults (no Atlas surface ladder, no cached scheme), so its
    // cards sat on black instead of the theme's ground. Both windows now share one boot recipe.
    #[test]
    fn the_popover_boots_with_the_same_cached_theme_as_the_main_window() {
        let c = cache("dark", true);
        let (theme, js) = window_boot(Some(&c));
        assert_eq!(theme, Some(tauri::Theme::Dark));
        assert_eq!(js, init_script(Some(&c)));
        assert!(js.contains("--ca-surface-base"));
    }

    #[test]
    fn a_light_cache_under_the_system_scheme_paints_light_and_leaves_the_window_to_macos() {
        let (theme, js) = window_boot(Some(&cache("system", false)));
        assert_eq!(theme, None);
        assert!(js.contains("classList.toggle('dark',false)"));
    }

    #[test]
    fn without_a_cache_the_popover_follows_macos_and_replays_nothing() {
        let (theme, js) = window_boot(None);
        assert_eq!(theme, None);
        assert!(!js.contains("setProperty"));
    }

    // Incident (Windows, first run): WebView2 runs initialization scripts before <html> exists, so
    // `document.documentElement.style` threw on every load and the cached theme was never applied. The
    // script waits for the element instead of assuming it.
    #[test]
    fn init_script_waits_for_the_html_element_instead_of_assuming_it() {
        let js = init_script(Some(&cache("dark", true)));
        assert!(js.contains("if(!h)return false"), "{js}");
        assert!(js.contains("new MutationObserver"), "{js}");
        assert!(js.contains("o.observe(document,{childList:true})"), "{js}");
        // Every use of the element is behind the guard.
        let guard = js.find("if(!h)return false").unwrap();
        assert!(js.find(".style").unwrap() > guard);
    }

    #[test]
    fn init_script_escapes_values_instead_of_splicing_them() {
        let mut c = cache("system", false);
        c.name = r#"x"});alert(1);({"#.into();
        let js = init_script(Some(&c));
        assert!(js.contains(r#"dataset.atlasTheme="x\"});alert(1);({""#));
    }

    #[test]
    fn no_cache_means_no_script_and_the_system_appearance() {
        assert!(!init_script(None).contains("documentElement"));
        assert_eq!(window_theme(None), None);
    }

    #[test]
    fn bench_folders_reach_the_page_escaped_and_only_when_named() {
        assert_eq!(bench_script(None), "");
        assert_eq!(bench_script(Some("".into())), "");
        let joined = std::env::join_paths(["a", "b\"c"]).map(Some);
        // Windows cannot join a path holding a quote: the plain pair still proves the split.
        let joined = joined.unwrap_or_else(|_| std::env::join_paths(["a", "b"]).ok());
        let js = bench_script(joined);
        assert!(js.starts_with("window.__ATLAS_BENCH__=[\"a\",\"b"), "{js}");
        assert!(js.ends_with("\"];"), "{js}");
    }

    #[test]
    fn window_theme_follows_the_scheme_preference() {
        assert_eq!(
            window_theme(Some(&cache("dark", true))),
            Some(tauri::Theme::Dark)
        );
        assert_eq!(
            window_theme(Some(&cache("light", false))),
            Some(tauri::Theme::Light)
        );
    }

    // UX audit row 2: a window pinned under `scheme: system` answers `prefers-color-scheme` with its own pin, so a
    // macOS switch between light and dark never reached the page, also after a relaunch.
    #[test]
    fn window_theme_is_left_to_macos_in_system_mode() {
        assert_eq!(window_theme(Some(&cache("system", true))), None);
        assert_eq!(window_theme(Some(&cache("system", false))), None);
    }

    #[test]
    fn under_a_fixed_scheme_the_applied_theme_wins() {
        // A theme of the other appearance cannot happen through the UI, but the cache is a file: the applied theme
        // is what the page paints.
        assert_eq!(
            window_theme(Some(&cache("dark", false))),
            Some(tauri::Theme::Light)
        );
    }

    #[test]
    fn a_cache_file_without_variables_is_ignored() {
        let c: ThemeCache = serde_json::from_str(r#"{"name":"x"}"#).unwrap();
        assert!(c.vars.is_empty());
        assert_eq!(c.scheme, "system");
        assert!(c.dark);
    }

    // Incident (#591, Linux CI): a warm start "never reported app_ready". The bench reads the page's `js:ready:gate`
    // mark from this file, and marks come from several threads (`boot_mark` runs on the main thread, `app_ready` and
    // the deadline on the async runtime, the window setup on others). `writeln!` on an unbuffered `File` is one
    // `write` per piece of the line, so two marks written at the same moment interleaved into garbage and neither line
    // could be parsed.
    #[test]
    fn marks_written_at_the_same_moment_stay_whole_lines() {
        let dir = std::env::temp_dir().join(format!("atlas-boot-trace-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("trace.txt");
        let _ = std::fs::remove_file(&path);
        let (threads, per) = (8, 1500);
        let go = std::sync::Barrier::new(threads);
        std::thread::scope(|s| {
            for t in 0..threads {
                let (path, go) = (&path, &go);
                s.spawn(move || {
                    go.wait();
                    for i in 0..per {
                        append_mark(path, 1234.5 + i as f64, &format!("js:ready:gate:{t}:{i}"));
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        let bad: Vec<&str> = text
            .lines()
            .filter(|l| {
                let mut p = l.splitn(2, ' ');
                let (ms, name) = (p.next().unwrap_or(""), p.next().unwrap_or(""));
                ms.parse::<f64>().is_err()
                    || !name.starts_with("js:ready:gate:")
                    || name.contains(' ')
            })
            .collect();
        assert!(
            bad.is_empty(),
            "{} garbled lines, first: {:?}",
            bad.len(),
            bad.first()
        );
        assert_eq!(text.lines().count(), threads * per);
    }
}
