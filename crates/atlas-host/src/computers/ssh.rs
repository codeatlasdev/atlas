//! The SSH route: put Atlas on a host that has none, start its hostd, and forward its socket. The desktop's SSH hosts
//! (`remote.rs`) and `machine add user@host` take this one path.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use atlas_core::ipc;
use atlas_core::progress::Coded;
use atlas_core::ssh::{SshTarget, shq, ssh_bin, valid_target};
use atlas_core::sys::CommandExt as _;
use serde_json::json;
use tokio::process::{Child, Command};

use crate::HostClient;

/// `atlas-<version>-<target>.tar.gz`, the CLI asset of a release.
pub fn asset_name(version: &str, target: &str) -> String {
    format!("atlas-{version}-{target}.tar.gz")
}

/// Where the release asset of `version` for `target` is published.
pub fn asset_url(version: &str, target: &str) -> String {
    format!(
        "https://github.com/codeatlasdev/atlas/releases/download/v{version}/{}",
        asset_name(version, target)
    )
}

/// The release that runs on a host of `system` (`uname -s`) and `arch` (`uname -m`), when there is one.
fn release_target(system: &str, arch: &str) -> Option<&'static str> {
    match (system, arch) {
        ("Linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("Linux", "aarch64" | "arm64") => Some("aarch64-unknown-linux-gnu"),
        ("Darwin", "arm64" | "aarch64") => Some("aarch64-apple-darwin"),
        _ => None,
    }
}

/// Run on the host: download `url`, check it against `url.sha256`, and only then put `atlas` in `~/.atlas/bin`.
fn download_script(url: &str) -> String {
    format!(
        r#"set -e
mkdir -p "$HOME/.atlas/bin"
t=$(mktemp "$HOME/.atlas/bin/dl-XXXXXX")
trap 'rm -rf "$t" "$t.d"' EXIT
curl -fsSL {url} -o "$t"
want=$(curl -fsSL {sha} | awk '{{print $1}}')
if command -v sha256sum >/dev/null 2>&1; then got=$(sha256sum "$t"); else got=$(shasum -a 256 "$t"); fi
got=$(printf '%s\n' "$got" | awk '{{print $1}}')
[ -n "$want" ] && [ "$want" = "$got" ] || {{ echo 'checksum mismatch' >&2; exit 1; }}
mkdir "$t.d"
tar -xzf "$t" -C "$t.d" atlas
chmod +x "$t.d/atlas"
mv "$t.d/atlas" "$HOME/.atlas/bin/atlas""#,
        url = shq(url),
        sha = shq(&format!("{url}.sha256")),
    )
}

/// Run on the host: start hostd, detached from the SSH session so it survives the tunnel dropping, and print its token.
const START: &str = r#"A="$HOME/.atlas/bin/atlas"
"$A" hostd --status >/dev/null 2>&1 || {
  if command -v setsid >/dev/null 2>&1; then setsid "$A" hostd >>"$HOME/.atlas/hostd.log" 2>&1 </dev/null &
  else nohup "$A" hostd >>"$HOME/.atlas/hostd.log" 2>&1 </dev/null & fi
  sleep 1
}
"$A" hostd --status >/dev/null && cat "$HOME/.atlas/hostd.token""#;

/// Why a host did not get ready. The words are ssh's and the host's own; a screen says its own sentence by variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// Not an address ssh takes.
    Target,
    NoAnswer {
        seconds: u64,
    },
    Spawn {
        program: &'static str,
        error: String,
    },
    Refused {
        detail: String,
    },
    NoHome,
    /// No Atlas there, none in `path` on this computer to upload, and the release could not be downloaded (`why`).
    NoAtlas {
        arch: String,
        system: String,
        path: PathBuf,
        why: String,
    },
    Upload,
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Target => f.write_str("not an ssh address"),
            Self::NoAnswer { seconds } => write!(f, "no answer within {seconds}s"),
            Self::Spawn { program, error } => write!(f, "{program} did not run: {error}"),
            Self::Refused { detail } => f.write_str(detail),
            Self::NoHome => f.write_str("the host has no $HOME"),
            Self::NoAtlas {
                arch, system, why, ..
            } => write!(f, "Atlas could not be put there ({system} {arch}): {why}"),
            Self::Upload => f.write_str("the upload of Atlas failed"),
        }
    }
}

impl From<Fail> for Coded {
    fn from(e: Fail) -> Self {
        let why = e.to_string();
        Coded::new(super::SSH, json!({"why": why}), format!("ssh: {why}"))
    }
}

/// Where Atlas binaries to upload are kept.
pub fn upload_dir() -> PathBuf {
    dirs::home_dir().unwrap_or_default().join(".atlas/remote")
}

/// `script` on the host, its output.
pub async fn run(t: &SshTarget, script: &str, timeout: Duration) -> Result<String, Fail> {
    let out = tokio::time::timeout(
        timeout,
        Command::new(ssh_bin())
            .no_window()
            .args(t.raw_argv(script))
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| Fail::NoAnswer {
        seconds: timeout.as_secs(),
    })?
    .map_err(|e| Fail::Spawn {
        program: "ssh",
        error: e.to_string(),
    })?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(&out.stderr);
    let detail = match stderr.trim() {
        "" => out.status.to_string(),
        s => s.to_string(),
    };
    Err(Fail::Refused { detail })
}

/// Told when a step (`reach`, `install`, `start`) starts and ends.
pub type Step<'a> = &'a (dyn Fn(&'static str, bool) + Send + Sync);

/// A host whose hostd runs.
pub struct Ready {
    pub home: String,
    pub token: String,
}

/// Put Atlas on the host when it has none (this computer's copy for its system, else this version's release, checked
/// against its checksum) and start its hostd.
pub async fn prepare(t: &SshTarget, step: Step<'_>) -> Result<Ready, Fail> {
    step("reach", false);
    let probe = run(
        t,
        r#"printf '%s\n' "$HOME" "$(uname -m)" "$(uname -s)"; test -x "$HOME/.atlas/bin/atlas" && echo yes || echo no"#,
        Duration::from_secs(20),
    )
    .await?;
    let mut l = probe.lines();
    let (home, arch, system, has) = (
        l.next().unwrap_or("").to_string(),
        l.next().unwrap_or(""),
        l.next().unwrap_or(""),
        l.next() == Some("yes"),
    );
    if home.is_empty() {
        return Err(Fail::NoHome);
    }
    step("reach", true);
    if !has {
        step("install", false);
        install(t, system, arch).await?;
        step("install", true);
    }
    step("start", false);
    let token = run(t, START, Duration::from_secs(30)).await?;
    step("start", true);
    Ok(Ready {
        home,
        token: token.trim().to_string(),
    })
}

/// `uname -s` in lower case and `uname -m` of a host Atlas runs on, as constants of ours.
fn known_host(system: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    let system = match system {
        "Linux" => "linux",
        "Darwin" => "darwin",
        _ => return None,
    };
    let arch = ["x86_64", "aarch64", "arm64"]
        .into_iter()
        .find(|a| *a == arch)?;
    Some((system, arch))
}

async fn install(t: &SshTarget, system: &str, arch: &str) -> Result<(), Fail> {
    // Both words are the host's own: only the known ones become part of a path on this computer.
    let Some((lower, arch_name)) = known_host(system, arch) else {
        return Err(Fail::NoAtlas {
            arch: crate::mobile::plain(arch, 16),
            system: crate::mobile::plain(system, 16).to_lowercase(),
            path: upload_dir(),
            why: "there is no release for this system".into(),
        });
    };
    let local = upload_dir().join(format!("atlas-{arch_name}-{lower}"));
    let missing = |why: String| Fail::NoAtlas {
        arch: arch_name.to_string(),
        system: lower.to_string(),
        path: local.clone(),
        why,
    };
    if !local.is_file() {
        let target = release_target(system, arch)
            .ok_or_else(|| missing("there is no release for this system".into()))?;
        let url = asset_url(env!("CARGO_PKG_VERSION"), target);
        return run(t, &download_script(&url), Duration::from_secs(600))
            .await
            .map(drop)
            .map_err(|e| missing(e.to_string()));
    }
    run(t, "mkdir -p ~/.atlas/bin", Duration::from_secs(15)).await?;
    let st = Command::new("scp")
        .no_window()
        .args(t.scp_argv(&local, ".atlas/bin/atlas"))
        .status()
        .await
        .map_err(|e| Fail::Spawn {
            program: "scp",
            error: e.to_string(),
        })?;
    if !st.success() {
        return Err(Fail::Upload);
    }
    run(t, "chmod +x ~/.atlas/bin/atlas", Duration::from_secs(15))
        .await
        .map(drop)
}

/// The host a person typed.
pub struct Target(pub SshTarget);

impl Target {
    pub fn parse(s: &str) -> Result<Self, Coded> {
        let s = s.trim();
        valid_target(s).map_err(|_| Coded::from(Fail::Target))?;
        Ok(Self(SshTarget::new(s, None)))
    }
}

/// `ssh -N -L` to a host's hostd socket, ended when this is dropped.
pub struct Tunnel {
    sock: PathBuf,
    token: String,
    child: parking_lot::Mutex<Child>,
}

impl Tunnel {
    /// Prepare the host and forward its socket into `dir`.
    pub async fn open(t: &Target, dir: &Path, step: Step<'_>) -> Result<Self, Coded> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let ready = prepare(&t.0, step).await?;
        std::fs::create_dir_all(dir).map_err(|e| {
            Coded::from(Fail::Refused {
                detail: e.to_string(),
            })
        })?;
        let sock = dir.join(format!("c{}.sock", NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_file(&sock);
        let child = Command::new(ssh_bin())
            .no_window()
            .args(t.0.tunnel_argv(&format!(
                "{}:{}/.atlas/hostd.sock",
                sock.display(),
                ready.home
            )))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                Coded::from(Fail::Spawn {
                    program: "ssh",
                    error: e.to_string(),
                })
            })?;
        let tunnel = Self {
            sock,
            token: ready.token,
            child: parking_lot::Mutex::new(child),
        };
        for _ in 0..50 {
            if ipc::connect(&tunnel.sock).await.is_ok() {
                return Ok(tunnel);
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Err(Fail::Refused {
            detail: "the forwarded socket never answered".into(),
        }
        .into())
    }

    pub(crate) fn alive(&self) -> bool {
        matches!(self.child.lock().try_wait(), Ok(None))
    }

    pub(crate) fn token(&self) -> &str {
        &self.token
    }

    pub(crate) async fn stream(&self) -> Result<(ipc::ReadHalf, ipc::WriteHalf), String> {
        let s = ipc::connect(&self.sock).await.map_err(|e| e.to_string())?;
        Ok(ipc::split(s))
    }

    /// A client of the host's hostd, as the person who opened the tunnel.
    pub(crate) async fn client(&self) -> Result<HostClient, Coded> {
        HostClient::connect(&self.sock, &self.token, "desktop")
            .await
            .map_err(|e| {
                Fail::Refused {
                    detail: format!("{e:#}"),
                }
                .into()
            })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::process::Command;

    use super::*;

    /// The script a host runs, against a release made on disk: a file that does not match its checksum is never
    /// installed.
    #[test]
    fn only_a_download_that_matches_its_checksum_is_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path();
        std::fs::write(p.join("atlas"), "#!/bin/sh\necho new\n").unwrap();
        let run = |script: &str| {
            Command::new("sh")
                .args(["-c", script])
                .env("HOME", p.join("home"))
                .current_dir(p)
                .status()
                .unwrap()
                .success()
        };
        assert!(run(
            "tar -czf a.tar.gz atlas && { sha256sum a.tar.gz 2>/dev/null || shasum -a 256 a.tar.gz; } > a.tar.gz.sha256"
        ));
        let script = download_script(&format!("file://{}/a.tar.gz", p.display()));
        let installed = p.join("home/.atlas/bin/atlas");
        std::fs::write(p.join("a.tar.gz.sha256"), "00  a.tar.gz\n").unwrap();
        assert!(!run(&script));
        assert!(!installed.exists());
        assert!(run(
            "{ sha256sum a.tar.gz 2>/dev/null || shasum -a 256 a.tar.gz; } > a.tar.gz.sha256"
        ));
        assert!(run(&script));
        assert!(installed.is_file());
    }

    /// A hostile host answers `uname` with a path: nothing of it reaches a path of this computer.
    #[test]
    fn only_a_known_system_and_arch_name_a_file_to_upload() {
        assert_eq!(known_host("Linux", "x86_64"), Some(("linux", "x86_64")));
        assert_eq!(known_host("Darwin", "arm64"), Some(("darwin", "arm64")));
        for (system, arch) in [
            ("y/../../../.ssh/id_ed25519", "x86_64"),
            ("Linux", "x/../../.."),
            ("Linux", ""),
            ("FreeBSD", "amd64"),
        ] {
            assert_eq!(known_host(system, arch), None, "{system} {arch}");
        }
    }

    #[test]
    fn what_is_not_an_address_is_refused_before_ssh_runs() {
        for bad in ["", "-oProxyCommand=x", "a b"] {
            assert!(Target::parse(bad).is_err(), "{bad:?}");
        }
        assert!(Target::parse(" me@box ").is_ok());
    }
}
