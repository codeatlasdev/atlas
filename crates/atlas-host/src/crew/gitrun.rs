//! Every git command hostd runs on a crew checkout goes through [`Git`], which decides who runs it.
//!
//! A crewmate that runs as its own Linux user controls its tree, `.git/config` included, and git runs
//! what that config names (`core.fsmonitor`, filters, `core.sshCommand`, credential helpers). So hostd, the
//! crew user, never runs git in such a tree: [`Git::crewmate`] asks the spawn helper to run it as the
//! crewmate (`Request::Git`), where the crewmate's own command is only the crewmate's. Everywhere else
//! (no isolation, a project path on the server) git runs here as it always did. Security review of #448, B2.

use atlas_core::sys::CommandExt as _;
use std::path::Path;
use std::process::Output;

use super::proc;
use super::project::git_program;
#[cfg(unix)]
use super::spawn::{client::Client, protocol::GitReq};

/// Who runs git.
#[derive(Debug, Clone)]
pub struct Git(How);

#[derive(Debug, Clone)]
enum How {
    /// hostd itself: a tree nobody else controls.
    Local {
        /// The token of the crewmate's project (its own, or the app's) for the commands that talk to the network;
        /// without one, the server's `gh` login answers.
        token: Option<String>,
    },
    /// The crewmate `user`, through the spawn helper.
    #[cfg(unix)]
    Crewmate {
        client: Client,
        user: String,
        /// The crewmate's **own** GitHub token (its `GITHUB_TOKEN` secret), the only one its git processes ever get.
        token: Option<String>,
    },
}

impl Git {
    /// Git run by hostd, for a tree that is not an isolated crewmate's.
    pub fn local() -> Self {
        Self(How::Local { token: None })
    }

    /// Git run as `user` by the spawn helper listening on `socket`.
    #[cfg(unix)]
    pub fn crewmate(socket: &Path, user: String) -> Self {
        Self(How::Crewmate {
            client: Client::at(socket),
            user,
            token: None,
        })
    }

    /// This git with the crewmate's own GitHub token, for the commands that talk to the network. Nothing else is
    /// ever a crewmate's token: the crew user's `gh` login is never given to a process that runs as a crewmate (it
    /// reaches every repository the operator's account can); without a token of its own the crewmate clones and
    /// fetches from a mirror hostd keeps ([`super::mirror`]). On [`Git::local`] it answers in place of the server's `gh` login.
    pub fn with_token(mut self, own: Option<String>) -> Self {
        let own = own.filter(|t| !t.is_empty());
        match &mut self.0 {
            How::Local { token } => *token = own,
            #[cfg(unix)]
            How::Crewmate { token, .. } => *token = own,
        }
        self
    }

    /// Whether these git processes carry a token of the project's (the crewmate's own, or the app's).
    pub fn has_own_token(&self) -> bool {
        match &self.0 {
            How::Local { token } => token.is_some(),
            #[cfg(unix)]
            How::Crewmate { token, .. } => token.is_some(),
        }
    }

    /// Whether the helper runs it as a crewmate.
    pub fn is_crewmate(&self) -> bool {
        match &self.0 {
            How::Local { .. } => false,
            #[cfg(unix)]
            How::Crewmate { .. } => true,
        }
    }

    /// `git <args>` in `cwd` to the end, without network credentials. Blocking: for the callers that
    /// are not async (the guards of an attachment, the repo check).
    pub fn run_sync(&self, cwd: &Path, args: &[&str]) -> Result<Output, String> {
        match &self.0 {
            // Not `git_program()`: that is the test override of the checkout, which a fake may hang.
            // tree-access: this is the one place that decides who runs git: the crewmate through the helper, hostd itself only for a tree of its own
            How::Local { .. } => std::process::Command::new("git")
                .no_window()
                .args(args)
                .current_dir(cwd)
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|e| format!("git error: {e}")),
            #[cfg(unix)]
            How::Crewmate { client, user, .. } => ask(client, request(user, cwd, args, None)),
        }
    }

    /// [`Git::run_sync`], bounded by [`proc::call_deadline`] and ended with its process tree when the
    /// future is dropped (a cancelled task). `cwd: None` is hostd's own directory (only for
    /// [`Git::local`]: a crewmate's git always has a tree).
    pub async fn run(&self, cwd: Option<&Path>, args: &[&str]) -> Result<Output, String> {
        self.run_with(cwd, args, false, None).await
    }

    /// [`Git::run`] for a command that talks to the network (`clone`, `fetch`, `pull`). Run as a
    /// crewmate it gets the crewmate's own GitHub token if it has one ([`Git::with_token`]) and none otherwise.
    pub async fn run_net(&self, cwd: Option<&Path>, args: &[&str]) -> Result<Output, String> {
        self.run_with(cwd, args, true, None).await
    }

    /// [`Git::run`] with `GIT_INDEX_FILE` set to `index`. Only hostd's own git: the spawn helper takes no environment.
    pub async fn run_with_index(
        &self,
        cwd: &Path,
        index: &Path,
        args: &[&str],
    ) -> Result<Output, String> {
        match &self.0 {
            How::Local { .. } => self.run_with(Some(cwd), args, false, Some(index)).await,
            #[cfg(unix)]
            How::Crewmate { .. } => {
                Err("git error: no index of hostd's for a crewmate's git".into())
            }
        }
    }

    async fn run_with(
        &self,
        cwd: Option<&Path>,
        args: &[&str],
        net: bool,
        index: Option<&Path>,
    ) -> Result<Output, String> {
        match &self.0 {
            How::Local { token } => {
                // tree-access: this is the one place that decides who runs git: the crewmate through the helper, hostd itself only for a tree of its own
                let mut cmd = tokio::process::Command::new(git_program());
                cmd.no_window();
                cmd.args(args);
                // hostd's own git: its own setup (the `gh` credential helper) answers a password prompt, unless the
                // project has a token of its own.
                if net && let Some(token) = token {
                    cmd.envs([
                        ("GIT_CONFIG_COUNT", "2"),
                        ("GIT_CONFIG_KEY_0", "credential.helper"),
                        ("GIT_CONFIG_VALUE_0", ""),
                        ("GIT_CONFIG_KEY_1", "credential.https://github.com.helper"),
                        ("GIT_CONFIG_VALUE_1", super::mirror::HELPER),
                        ("ATLAS_GIT_TOKEN", token.as_str()),
                    ]);
                }
                if matches!(args.first(), Some(&"commit" | &"commit-tree")) {
                    cmd.envs(super::spawn::validate::COMMIT_IDENTITY);
                }
                if let Some(d) = cwd {
                    cmd.current_dir(d);
                }
                if let Some(index) = index {
                    cmd.env("GIT_INDEX_FILE", index);
                }
                proc::run_bounded(&mut cmd, "git", proc::call_deadline())
                    .await
                    .map_err(|e| format!("git error: {e}"))
            }
            #[cfg(unix)]
            How::Crewmate {
                client,
                user,
                token,
            } => {
                let cwd = cwd.ok_or("git error: no directory to run in")?;
                let token = if net { token.clone() } else { None };
                let (client, req) = (client.clone(), request(user, cwd, args, token));
                tokio::task::spawn_blocking(move || ask(&client, req))
                    .await
                    .map_err(|e| format!("git error: {e}"))?
            }
        }
    }
}

/// The error of a git call that did not succeed: `git error: <stderr>`. Git does not say everything on stderr (`git
/// commit` with nothing to commit exits 1 and writes to stdout), so with an empty stderr the error is what it printed
/// and how it ended, never a bare "git error: ".
pub(super) fn failure(out: &Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let stderr = stderr.trim();
    if !stderr.is_empty() {
        return format!("git error: {stderr}");
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    match stdout.trim() {
        "" => format!("git error: git ended with {}", ended(&out.status)),
        said => format!("git error: {said} (git ended with {})", ended(&out.status)),
    }
}

/// How a process ended, the same on every OS (`ExitStatus`'s `Display` says "exit status: 1" on Unix and "exit code: 1"
/// on Windows): `exit code 1`, or on Unix the signal that killed it.
fn ended(status: &std::process::ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("exit code {code}");
    }
    #[cfg(unix)]
    if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(status) {
        return format!("signal {signal}");
    }
    "no exit code".to_string()
}

#[cfg(unix)]
fn request(user: &str, cwd: &Path, args: &[&str], token: Option<String>) -> GitReq {
    GitReq {
        user: user.to_string(),
        args: args.iter().map(|a| a.to_string()).collect(),
        cwd: cwd.to_string_lossy().into_owned(),
        token,
        timeout_secs: proc::call_deadline().as_secs().max(1),
    }
}

#[cfg(unix)]
fn ask(client: &Client, req: GitReq) -> Result<Output, String> {
    use std::os::unix::process::ExitStatusExt;
    let secs = req.timeout_secs;
    let out = client.git(&req).map_err(|e| format!("git error: {e}"))?;
    if out.timed_out {
        return Err(format!("git error: git: timed out after {secs}s"));
    }
    Ok(Output {
        // The wait status: the code in the high byte, or the signal in the low one.
        status: std::process::ExitStatus::from_raw(out.code.map_or(9, |c| (c & 0xff) << 8)),
        stdout: out.stdout,
        stderr: out.stderr.into_bytes(),
    })
}
