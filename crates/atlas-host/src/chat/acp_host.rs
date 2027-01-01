//! What an ACP agent asks of its client, done by hostd: reading and writing text files of the project, and running
//! commands in it. A path outside the chat's folder is refused, by where it really points. Permission is not checked
//! here: the agent's own requests are the person's cards, and its process already acts with the person's rights.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::watch;

use super::session::{Chat, Cx, Inner};
use super::{commands, engine};
use crate::server::Hub;

/// The largest text file read or written.
const FILE_MAX: u64 = 4 * 1024 * 1024;
/// The most of a command's output kept, whatever the agent asks for.
const OUTPUT_MAX: usize = 1024 * 1024;
/// The commands one chat may have at once.
const SHELLS_MAX: usize = 32;

/// A JSON-RPC error: code and message.
type Refusal = (i64, String);

fn invalid(why: impl Into<String>) -> Refusal {
    (-32602, why.into())
}

fn failed(why: impl std::fmt::Display) -> Refusal {
    (-32603, why.to_string())
}

/// `path` if it is inside `root` once every link on the way is followed.
fn inside(root: &Path, path: &str) -> Result<PathBuf, Refusal> {
    let path = Path::new(path);
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(invalid("the path must be absolute and without `..`"));
    }
    let root = std::fs::canonicalize(root).map_err(failed)?;
    // The deepest part that exists says where the rest would land. A link that points nowhere cannot be followed.
    let mut there = path;
    while std::fs::symlink_metadata(there).is_err() {
        there = there.parent().ok_or_else(|| invalid("no such directory"))?;
    }
    let real = std::fs::canonicalize(there).map_err(|_| invalid("a link leads nowhere"))?;
    let rest = path.strip_prefix(there).map_err(failed)?;
    let full = if rest.as_os_str().is_empty() {
        real
    } else {
        real.join(rest)
    };
    if !full.starts_with(&root) {
        return Err(invalid("the path is outside the project"));
    }
    Ok(full)
}

fn read(root: &Path, p: &Value) -> Result<Value, Refusal> {
    let path = inside(root, p["path"].as_str().unwrap_or_default())?;
    let meta = std::fs::metadata(&path).map_err(|_| (-32002, "no such file".to_string()))?;
    if !meta.is_file() || meta.len() > FILE_MAX {
        return Err(invalid("not a text file of a size to read"));
    }
    let all = std::fs::read_to_string(&path).map_err(failed)?;
    let skip = p["line"].as_u64().unwrap_or(1).saturating_sub(1);
    let take = p["limit"].as_u64().unwrap_or(u64::MAX);
    let content = if skip == 0 && take == u64::MAX {
        all
    } else {
        all.split_inclusive('\n')
            .skip(usize::try_from(skip).unwrap_or(usize::MAX))
            .take(usize::try_from(take).unwrap_or(usize::MAX))
            .collect()
    };
    Ok(json!({ "content": content }))
}

fn write(root: &Path, p: &Value) -> Result<Value, Refusal> {
    let path = inside(root, p["path"].as_str().unwrap_or_default())?;
    let content = p["content"].as_str().ok_or_else(|| invalid("no content"))?;
    if content.len() as u64 > FILE_MAX {
        return Err(invalid("too large"));
    }
    // A hook or a config of git runs commands the person never reads.
    if path
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return Err(invalid("git's own files are not written for an agent"));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    std::fs::write(&path, content).map_err(failed)?;
    Ok(json!({}))
}

#[derive(Default)]
struct Kept {
    out: Vec<u8>,
    /// The bytes kept at most.
    limit: usize,
    truncated: bool,
    exit: Option<Value>,
    /// The tool call that shows it.
    call_id: Option<String>,
}

impl Kept {
    fn push(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
        if self.out.len() > self.limit {
            self.out.drain(..self.out.len() - self.limit);
            self.truncated = true;
        }
    }

    /// The output from its first whole character.
    fn text(&self) -> String {
        let start = self
            .out
            .iter()
            .position(|b| b & 0xC0 != 0x80)
            .unwrap_or(self.out.len());
        String::from_utf8_lossy(&self.out[start..]).into_owned()
    }
}

struct Shell {
    kept: Arc<Mutex<Kept>>,
    pid: Option<u32>,
    done: watch::Receiver<bool>,
    released: bool,
}

impl Shell {
    fn kill(&self) {
        if let Some(pid) = self.pid
            && !*self.done.borrow()
        {
            atlas_core::sys::kill_tree(pid);
        }
    }
}

/// The commands of one chat's engine: they end with it.
#[derive(Default)]
pub(super) struct Shells {
    all: HashMap<String, Shell>,
    next: u64,
}

impl Drop for Shells {
    fn drop(&mut self) {
        self.all.values().for_each(Shell::kill);
    }
}

impl Shells {
    fn get(&self, p: &Value) -> Result<&Shell, Refusal> {
        p["terminalId"]
            .as_str()
            .and_then(|id| self.all.get(id))
            .filter(|s| !s.released)
            .ok_or_else(|| invalid("no such terminal"))
    }

    /// What `terminal` printed, for the call that showed it.
    pub(super) fn output(&self, terminal: &str) -> Option<String> {
        self.all.get(terminal).map(|s| s.kept.lock().text())
    }

    /// The turn is over: what was released is not shown again.
    pub(super) fn forget_released(&mut self) {
        self.all.retain(|_, s| !s.released);
    }

    /// Call `call_id` shows `terminal`: its output is peeked under it.
    pub(super) fn show(&self, terminal: &str, call_id: &str) -> Option<String> {
        let shell = self.all.get(terminal)?;
        let mut kept = shell.kept.lock();
        kept.call_id = Some(call_id.into());
        Some(kept.text())
    }
}

/// Read `pipe` into `kept`, telling the call that shows it.
fn follow(
    pipe: Option<impl AsyncRead + Unpin + Send + 'static>,
    kept: Arc<Mutex<Kept>>,
    hub: Arc<Hub>,
    chat: Arc<Chat>,
) -> Option<tokio::task::JoinHandle<()>> {
    let mut pipe = pipe?;
    Some(tokio::spawn(async move {
        let mut buffer = [0; 8192];
        while let Ok(n @ 1..) = pipe.read(&mut buffer).await {
            let call = {
                let mut kept = kept.lock();
                kept.push(&buffer[..n]);
                kept.call_id.clone()
            };
            if let Some(call) = call {
                let text = String::from_utf8_lossy(&buffer[..n]);
                let mut inner = chat.inner.lock();
                let turn = inner.turn();
                inner.feed.peek(&hub, &turn, &call, &text);
            }
        }
    }))
}

impl Inner {
    fn start_shell(&mut self, cx: &Cx<'_>, p: &Value) -> Result<Value, Refusal> {
        if self.shells.all.len() >= SHELLS_MAX {
            return Err(failed("too many terminals: release some"));
        }
        let root = &self.record.cwd;
        let cwd = match p["cwd"].as_str() {
            Some(cwd) => inside(root, cwd)?,
            None => root.clone(),
        };
        let program = p["command"]
            .as_str()
            .filter(|c| !c.is_empty())
            .ok_or_else(|| invalid("no command"))?;
        let args: Vec<&str> = p["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        // Some agents send a whole shell line as the command.
        let mut cmd = if args.is_empty() && program.contains(char::is_whitespace) {
            let (shell, flag) = if cfg!(windows) {
                ("cmd", "/C")
            } else {
                ("sh", "-c")
            };
            // `detach_tokio` below creates it with no window.
            // ast-grep-ignore: child-without-no-window
            let mut cmd = tokio::process::Command::new(shell);
            cmd.arg(flag).arg(program);
            cmd
        } else {
            let found = atlas_core::login_env::which(program);
            let path = found.unwrap_or_else(|| PathBuf::from(program));
            // `detach_tokio` below creates it with no window.
            // ast-grep-ignore: child-without-no-window
            let mut cmd = tokio::process::Command::new(path);
            cmd.args(&args);
            cmd
        };
        let env = p["env"].as_array().into_iter().flatten().filter_map(|v| {
            Some((
                v["name"].as_str()?.to_string(),
                v["value"].as_str()?.to_string(),
            ))
        });
        cmd.current_dir(&cwd)
            .env_clear()
            .envs(engine::environment(Some(&self.record.conversation), &cwd))
            .envs(env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        atlas_core::sys::detach_tokio(&mut cmd);
        let mut child = cmd.spawn().map_err(|e| failed(format!("{program}: {e}")))?;
        let limit = p["outputByteLimit"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .unwrap_or(OUTPUT_MAX)
            .min(OUTPUT_MAX);
        let kept = Arc::new(Mutex::new(Kept {
            limit,
            ..Kept::default()
        }));
        let (hub, chat) = (cx.hub.clone(), cx.chat.clone());
        let readers = [
            follow(child.stdout.take(), kept.clone(), hub.clone(), chat.clone()),
            follow(child.stderr.take(), kept.clone(), hub, chat),
        ];
        let (done, watch) = watch::channel(false);
        let pid = child.id();
        let ended = kept.clone();
        tokio::spawn(async move {
            let status = child.wait().await.ok();
            // What it printed is in before its end is told; a process it left behind may hold the pipe.
            for reader in readers.into_iter().flatten() {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(1), reader).await;
            }
            let code = status.and_then(|s| s.code());
            #[cfg(unix)]
            let signal = status.and_then(|s| std::os::unix::process::ExitStatusExt::signal(&s));
            #[cfg(windows)]
            let signal: Option<i32> = None;
            ended.lock().exit =
                Some(json!({"exitCode": code, "signal": signal.map(|s| s.to_string())}));
            done.send_replace(true);
        });
        self.shells.next += 1;
        let id = format!("term-{}", self.shells.next);
        self.shells.all.insert(
            id.clone(),
            Shell {
                kept,
                pid,
                done: watch,
                released: false,
            },
        );
        Ok(json!({ "terminalId": id }))
    }

    /// The engine cannot take its session back: the message that waits is told what was said before it.
    pub(super) fn no_resume(&mut self, hub: &Hub) {
        let mut words = self.feed.words();
        // The message that is being sent is not part of what was before it.
        if words.last().is_some_and(|w| w.0) {
            words.pop();
        }
        if !words.is_empty() {
            self.driver.carry(commands::carried(&words).0);
        }
        self.record.resumable = false;
        self.say(hub, "session_lost", &[], Map::new());
    }

    /// The call shows a terminal: what it printed so far is peeked under it.
    pub(super) fn shell_shown(&mut self, hub: &Hub, call_id: &str, terminal: &str) {
        if let Some(so_far) = self.shells.show(terminal, call_id)
            && !so_far.is_empty()
        {
            let turn = self.turn();
            self.feed.peek(hub, &turn, call_id, &so_far);
        }
    }

    /// Put what hostd's terminals of a call printed into its output.
    pub(super) fn shell_output(&self, detail: &mut Value) {
        let printed: Vec<String> = detail["terminals"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|id| self.shells.output(id.as_str()?))
            .collect();
        if printed.is_empty() {
            return;
        }
        let before = detail["output"].as_str().filter(|o| !o.is_empty());
        let all: Vec<&str> = before
            .into_iter()
            .chain(printed.iter().map(String::as_str))
            .collect();
        detail["output"] = all.join("\n").into();
    }

    /// Answer the agent's request `v`, now or when the command it waits for ends.
    pub(super) fn client_request(&mut self, cx: &Cx<'_>, v: &Value) {
        let p = &v["params"];
        let result = match v["method"].as_str().unwrap_or_default() {
            "fs/read_text_file" => read(&self.record.cwd, p),
            "fs/write_text_file" => write(&self.record.cwd, p),
            "terminal/create" => self.start_shell(cx, p),
            "terminal/output" => self.shells.get(p).map(|s| {
                let kept = s.kept.lock();
                let mut out = Map::new();
                out.insert("output".into(), kept.text().into());
                out.insert("truncated".into(), kept.truncated.into());
                if let Some(exit) = &kept.exit {
                    out.insert("exitStatus".into(), exit.clone());
                }
                out.into()
            }),
            "terminal/wait_for_exit" => match self.shells.get(p) {
                Ok(shell) => {
                    let (kept, mut done) = (shell.kept.clone(), shell.done.clone());
                    let (chat, epoch, id) = (cx.chat.clone(), self.epoch, v["id"].clone());
                    tokio::spawn(async move {
                        let _ = done.wait_for(|d| *d).await;
                        let exit = kept.lock().exit.clone();
                        let inner = chat.inner.lock();
                        if let Some(engine) = inner.engine.as_ref().filter(|e| e.epoch == epoch) {
                            engine.write(&json!({"jsonrpc": "2.0", "id": id, "result": exit}));
                        }
                    });
                    return;
                }
                Err(e) => Err(e),
            },
            "terminal/kill" => self.shells.get(p).map(|s| {
                s.kill();
                json!({})
            }),
            "terminal/release" => self.shells.get(p).map(Shell::kill).map(|()| {
                let id = p["terminalId"].as_str().unwrap_or_default();
                if let Some(shell) = self.shells.all.get_mut(id) {
                    shell.released = true;
                }
                json!({})
            }),
            _ => Err((-32601, "not supported by this client".into())),
        };
        let reply = match result {
            Ok(result) => json!({"jsonrpc": "2.0", "id": v["id"], "result": result}),
            Err((code, message)) => json!({"jsonrpc": "2.0", "id": v["id"],
                "error": {"code": code, "message": message}}),
        };
        if let Some(engine) = &self.engine {
            engine.write(&reply);
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_really_inside_the_project_is_read_or_written() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("work");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(dir.path().join("secret"), "s").unwrap();
        std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::os::unix::fs::symlink(dir.path(), root.join("out")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("new"), root.join("dangling")).unwrap();
        let at = |p: &str| json!({"path": root.join(p), "content": "x"});

        assert_eq!(
            read(
                &root,
                &json!({"path": root.join("a.txt"), "line": 2, "limit": 1})
            )
            .unwrap(),
            json!({"content": "two\n"})
        );
        for outside in ["../secret", "out/secret", "dangling"] {
            assert!(read(&root, &at(outside)).is_err(), "read {outside}");
            assert!(write(&root, &at(outside)).is_err(), "write {outside}");
        }
        assert!(read(&root, &json!({"path": "a.txt"})).is_err(), "relative");
        assert!(write(&root, &at(".git/hooks/pre-commit")).is_err());
        assert!(write(&root, &at(".GIT/hooks/pre-commit")).is_err());
        assert!(write(&root, &at("out/new/deep.txt")).is_err());
        assert_eq!(std::fs::read(dir.path().join("secret")).unwrap(), b"s");
        assert!(!dir.path().join("new").exists());
        write(&root, &at("made/here.txt")).unwrap();
        assert_eq!(std::fs::read(root.join("made/here.txt")).unwrap(), b"x");
    }

    #[test]
    fn output_past_its_limit_keeps_the_end_from_a_whole_character() {
        let mut kept = Kept {
            limit: 4,
            ..Kept::default()
        };
        kept.push("abé".as_bytes());
        assert_eq!((kept.text().as_str(), kept.truncated), ("abé", false));
        kept.push(b"cd");
        assert_eq!((kept.text().as_str(), kept.truncated), ("écd", true));
        kept.push(b"e");
        assert_eq!(kept.text(), "cde");
    }
}
