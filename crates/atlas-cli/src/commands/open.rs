//! `atlas <path>` (open a folder or file in Atlas Desktop) and `atlas -- <cmd…>` (run a command
//! as an ad-hoc service of the current folder's stack). Neither needs an `atlas.yaml`.

use std::ffi::OsString;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use atlas_i18n::chrome::{Next, next_error};
use atlas_i18n::t;
use atlas_look::{Mark, Out};
use serde_json::json;

/// How long the desktop gets to answer `path_open` (it may have to register the project).
const OPEN_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a closed app gets to show its window.
const START_TIMEOUT: Duration = Duration::from_secs(60);

/// True when a word that is not a subcommand is meant as a path: `.`, `..`, anything with a
/// path separator, or a name `exists` finds on disk, with or without a `:line[:col]` after it.
/// Anything else is a mistyped subcommand.
pub fn is_path_word(word: &OsString, exists: impl Fn(&OsString) -> bool) -> bool {
    let w = word.to_string_lossy();
    w == "." || w == ".." || w.contains(['/', '\\']) || exists(&position(word, &exists).0)
}

/// `file`, `file:line` or `file:line:col`. A real file whose name ends like that wins.
fn position(
    word: &OsString,
    exists: &impl Fn(&OsString) -> bool,
) -> (OsString, Option<u32>, Option<u32>) {
    let plain = (word.clone(), None, None);
    if exists(word) {
        return plain;
    }
    let number = |text: &str| {
        let (rest, last) = text.rsplit_once(':')?;
        Some((rest.to_string(), last.parse::<u32>().ok()?))
    };
    let Some((rest, last)) = word.to_str().and_then(number) else {
        return plain;
    };
    match number(&rest) {
        Some((file, line)) if !exists(&OsString::from(&rest)) => {
            (file.into(), Some(line), Some(last))
        }
        _ => (rest.into(), Some(last), None),
    }
}

/// `atlas <path>` while main.rs still passes one word.
pub fn open_path(word: &OsString, _line: Option<u32>) -> Result<()> {
    open_paths(std::slice::from_ref(word), false)
}

/// `atlas <path>…`: open each in Atlas Desktop, like `code <path>`. Silent when it works; `json` says what opened.
pub fn open_paths(words: &[OsString], json: bool) -> Result<()> {
    let opened = open_all(words);
    if !json {
        return opened.map(drop);
    }
    match opened {
        Ok(opened) => println!("{}", json!({ "ok": true, "opened": opened })),
        Err(e) => {
            let next = e.downcast_ref::<Next>();
            println!(
                "{}",
                json!({
                    "ok": false,
                    "code": "open.failed",
                    "message": e.to_string(),
                    "next": next.map(|n| &n.command),
                })
            );
            std::process::exit(1);
        }
    }
    Ok(())
}

fn open_all(words: &[OsString]) -> Result<Vec<serde_json::Value>> {
    // Every path is checked before anything opens.
    let targets = words
        .iter()
        .map(|word| {
            let (file, line, col) = position(word, &|w| Path::new(w).exists());
            let path = absolute(Path::new(&file))?;
            if !path.exists() {
                let shown = path.display().to_string();
                bail!("{}", t!("cmd_link_open_missing", path = shown));
            }
            Ok((path, line, col))
        })
        .collect::<Result<Vec<_>>>()?;
    if !atlas_core::desktop_ctl::running() {
        start_desktop()?;
    }
    targets
        .into_iter()
        .map(|(path, line, col)| {
            let args = json!({ "path": path.to_string_lossy(), "line": line, "col": col });
            let reply = atlas_core::desktop_ctl::call("path_open", &args, OPEN_TIMEOUT)?;
            Ok(json!({
                "path": path,
                "line": line,
                "col": col,
                "project": describe(&path, &reply),
            }))
        })
        .collect()
}

/// Start the installed app and wait until its window answers, with one line on stderr that leaves nothing behind.
fn start_desktop() -> Result<()> {
    let app = super::desktop::installed_app()
        .ok_or_else(|| next_error(t!("cmd_link_desktop_not_installed"), "atlas app"))?;
    let shown = std::io::stderr().is_terminal().then(|| {
        let out = Out::stderr();
        out.said(Mark::Live, &out.dim(&t!("cmd_link_launching")))
    });
    if let Some(line) = &shown {
        eprint!("{line}");
    }
    let started = super::desktop::open(&app, &[]).and_then(|()| wait_for_window());
    if let Some(line) = &shown {
        eprint!("\r{}\r", " ".repeat(atlas_look::cells(line)));
    }
    started
}

fn wait_for_window() -> Result<()> {
    let started = Instant::now();
    loop {
        // The window answers `status`; a request sent before it listens is lost, so each try is short.
        let probe = atlas_core::desktop_ctl::call(
            "status",
            &json!({ "timeout_s": 0 }),
            Duration::from_secs(1),
        );
        if probe.is_ok() {
            return Ok(());
        }
        if started.elapsed() > START_TIMEOUT {
            return Err(next_error(t!("cmd_link_desktop_no_answer"), "atlas app"));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn describe(path: &Path, reply: &serde_json::Value) -> String {
    if reply["standalone"].as_bool() == Some(true) {
        return path.display().to_string();
    }
    reply["root"]
        .as_str()
        .map_or_else(|| path.display().to_string(), str::to_string)
}

/// The path as an absolute, `\\?\`-free, forward-slash-on-Windows path (what the desktop stores).
fn absolute(p: &Path) -> Result<PathBuf> {
    let full = std::path::absolute(p)
        .with_context(|| t!("cmd_link_resolve_failed", path = p.display().to_string()))?;
    let canon = dunce_canonical(&full);
    Ok(canon)
}

/// `canonicalize` without the Windows `\\?\` verbatim prefix; the plain path on any failure.
fn dunce_canonical(p: &Path) -> PathBuf {
    let c = atlas_core::paths::canonical(p).unwrap_or_else(|_| p.to_path_buf());
    let s = c.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => c,
    }
}

/// The shell command line for `atlas -- <argv…>`. One argument is a ready command line
/// (`atlas -- "bun dev"`); several are quoted for the platform shell so `node -e "code"` keeps
/// its argument boundaries.
pub fn command_line(argv: &[String]) -> String {
    match argv {
        [one] => one.clone(),
        many => many
            .iter()
            .map(|a| quote(a, cfg!(windows)))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

fn quote(arg: &str, windows: bool) -> String {
    let plain = !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./:=@%+,".contains(c));
    if plain {
        return arg.to_string();
    }
    if windows {
        // cmd.exe /s /c: double quotes group; embedded quotes are backslash-escaped for the
        // program's own argv parsing.
        format!("\"{}\"", arg.replace('"', "\\\""))
    } else {
        format!("'{}'", arg.replace('\'', r"'\''"))
    }
}

/// `atlas -- <cmd…>`: add the command as a service of `resolve(cwd)`'s stack.
pub async fn run_adhoc(argv: &[String]) -> Result<()> {
    if argv.is_empty() {
        bail!("{}", t!("cmd_link_adhoc_usage"));
    }
    let cwd = std::env::current_dir()?;
    let root = absolute(&atlas_core::project_root::resolve(&cwd))?;
    let command = command_line(argv);

    match atlas_tui::control::info(&root).await {
        Some(info) if info.mode == "runner" => {
            let resp =
                atlas_tui::control::call(&root, "add_service", json!({ "command": command }))
                    .await
                    .map_err(|e| anyhow::anyhow!(e))?;
            if !resp.ok {
                bail!(resp.error.unwrap_or_else(|| t!("cmd_link_add_refused")));
            }
            let data = resp.data.unwrap_or_default();
            report(
                &root,
                data["service"].as_str().unwrap_or("?"),
                data["port"].as_u64(),
            );
            Ok(())
        }
        Some(info) if info.is_busy() => {
            bail!("{}", t!("cmd_link_dev_busy"))
        }
        Some(info) => bail!(
            "{}",
            t!(
                "cmd_link_dev_in_terminal",
                root = root.display().to_string(),
                pid = info.pid
            )
        ),
        None => {
            let select = atlas_config::SelectionRequest::default();
            let adhoc = [command.clone()];
            match atlas_tui::detach(&root, &select, &adhoc).await? {
                atlas_tui::runner::Detached::Started { pid } => {
                    println!("{}", t!("cmd_link_runner_started", pid = pid));
                }
                atlas_tui::runner::Detached::AlreadyRunning { .. } => {
                    // Lost a race with another starter: it is a runner now, add live.
                    let resp = atlas_tui::control::call(
                        &root,
                        "add_service",
                        json!({ "command": command }),
                    )
                    .await
                    .map_err(|e| anyhow::anyhow!(e))?;
                    if !resp.ok {
                        bail!(resp.error.unwrap_or_else(|| t!("cmd_link_add_refused")));
                    }
                }
            }
            // The runner names it with the same function against the same config.
            let (mut cfg, _) = atlas_config::load_or_detect(&root)?;
            let name = atlas_config::adhoc::add_one(&mut cfg, &command);
            let port = cfg.services[&name].port.map(u64::from);
            report(&root, &name, port);
            Ok(())
        }
    }
}

fn report(root: &Path, service: &str, port: Option<u64>) {
    let log = root.join(".logs").join(format!("{service}.log"));
    let out = Out::stdout();
    let started = t!("cmd_link_service_started", service = service);
    println!("{}", out.said(Mark::Done, &out.strong(&started)));
    let logs = t!(
        "cmd_link_service_logs",
        path = atlas_look::tilde(&log).replace('\\', "/")
    );
    println!("    {}", out.dim(&logs));
    if let Some(p) = port {
        println!("    {}", out.dim(&t!("cmd_link_service_port", port = p)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> OsString {
        OsString::from(s)
    }

    // A loose text file opens in the light editor and no project is made for it: the CLI names the file, not the
    // folder it sits in (which the reply also carries).
    #[test]
    fn a_standalone_open_is_reported_by_the_file_not_its_folder() {
        let file = Path::new("/Users/m/Downloads/notes.md");
        let loose =
            json!({ "id": null, "root": "/Users/m/Downloads", "path": file, "standalone": true });
        assert_eq!(describe(file, &loose), "/Users/m/Downloads/notes.md");
        let project = json!({ "id": "p", "root": "/Users/m/repo", "path": "README.md" });
        assert_eq!(describe(file, &project), "/Users/m/repo");
    }

    #[test]
    fn dot_dotdot_and_separators_are_paths_even_when_nothing_exists() {
        let nothing = |_: &OsString| false;
        for word in [".", "..", "./dev", "no/such/dir", r"C:\no\such"] {
            assert!(is_path_word(&w(word), nothing), "{word}");
        }
        assert!(!is_path_word(&w("devv"), nothing));
    }

    #[test]
    fn a_bare_word_is_a_path_when_the_file_system_has_it() {
        let t = tempfile::tempdir().unwrap();
        let there = t.path().join("my-folder");
        std::fs::create_dir(&there).unwrap();
        let on_disk = |p: &OsString| Path::new(p).exists();
        assert!(is_path_word(&there.as_os_str().to_owned(), on_disk));
        assert!(!is_path_word(&w("definitely-not-a-thing-devv"), on_disk));
    }

    #[test]
    fn a_line_and_column_are_split_off_unless_the_file_is_named_like_that() {
        let real = |p: &OsString| ["a.ts", "odd:3"].contains(&p.to_str().unwrap());
        let at = |word| position(&w(word), &real);
        assert_eq!(at("a.ts:42"), (w("a.ts"), Some(42), None));
        assert_eq!(at("a.ts:42:7"), (w("a.ts"), Some(42), Some(7)));
        assert_eq!(at("odd:3"), (w("odd:3"), None, None));
        assert_eq!(at("odd:3:9"), (w("odd:3"), Some(9), None));
        assert!(is_path_word(&w("a.ts:42"), real));
        assert!(!is_path_word(&w("devv:1"), real));
    }

    #[test]
    fn one_argument_is_a_ready_command_line_and_several_are_quoted() {
        assert_eq!(command_line(&["bun dev".into()]), "bun dev");
        assert_eq!(
            command_line(&["node".into(), "server.js".into(), "--port=3000".into()]),
            "node server.js --port=3000"
        );
    }

    #[test]
    fn unix_quoting_keeps_argument_boundaries_and_single_quotes() {
        assert_eq!(quote("a b", false), "'a b'");
        assert_eq!(quote("it's", false), r"'it'\''s'");
        assert_eq!(quote("", false), "''");
        assert_eq!(quote("x.listen(4123)", false), "'x.listen(4123)'");
    }

    #[test]
    fn windows_quoting_uses_double_quotes_and_escapes_inner_ones() {
        assert_eq!(quote("a b", true), "\"a b\"");
        assert_eq!(quote(r#"say "hi""#, true), r#""say \"hi\"""#);
        assert_eq!(quote("plain-1.2", true), "plain-1.2");
    }

    // `atlas --` alone never gets here (clap shows the help), but `run_adhoc` is public: an empty command is
    // refused with the usage line, before it looks for a project or a runner.
    #[tokio::test]
    async fn an_empty_command_is_refused_with_the_usage_line() {
        let err = run_adhoc(&[]).await.unwrap_err().to_string();
        assert_eq!(err, t!("cmd_link_adhoc_usage"));
    }
}
