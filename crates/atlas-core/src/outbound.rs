//! The one door anything optional leaves the machine by: private reports ([`crate::report`]) and the usage signal
//! ([`crate::usage`]). Both go through [`Outbound`], and [`Outbound`] has nowhere to send while [`SEND_ENABLED`] is off.

use std::ffi::OsString;
use std::io::Write;
use std::process::{Command, Stdio};

/// The switch. Off until the owner has approved the privacy text (PRIVACY.md, "Reports and usage signal").
pub const SEND_ENABLED: bool = false;

const PRODUCTION: &str = "https://atlas.codeatlas.com.br/api";
/// Points a build at a local copy of the site functions. Only loopback is accepted: nothing leaves the machine.
pub const ENDPOINT_ENV: &str = "ATLAS_REPORT_ENDPOINT";

/// Unix seconds, for the callers of [`crate::report`] and [`crate::usage`].
pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub struct Outbound {
    endpoint: Option<String>,
    curl: OsString,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// This build has nowhere to send ([`SEND_ENABLED`] is off).
    Disabled,
    /// The server could not be reached.
    Offline,
    /// The server answered with this HTTP status.
    Refused(u16),
}

impl Refusal {
    /// Machine word of `--json` outputs.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Offline => "offline",
            Self::Refused(_) => "refused",
        }
    }
}

fn is_loopback(url: &str) -> bool {
    ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"]
        .iter()
        .find_map(|p| url.strip_prefix(p))
        .is_some_and(|rest| {
            let port = rest.split('/').next().unwrap_or("");
            !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
        })
}

fn resolve(enabled: bool, over: Option<String>) -> Option<String> {
    over.filter(|u| is_loopback(u))
        .or_else(|| enabled.then(|| PRODUCTION.to_string()))
        .map(|u| u.trim_end_matches('/').to_string())
}

impl Outbound {
    /// The door of this build.
    pub fn current() -> Self {
        Self::new(std::env::var(ENDPOINT_ENV).ok(), "curl")
    }

    /// [`Outbound::current`] with the override and the `curl` program given (the tests use a stub).
    pub fn new(over: Option<String>, curl: impl Into<OsString>) -> Self {
        Self {
            endpoint: resolve(SEND_ENABLED, over),
            curl: curl.into(),
        }
    }

    pub fn available(&self) -> bool {
        self.endpoint.is_some()
    }

    /// `method` `<endpoint>/<path>` with a JSON body. The body of a 2xx answer, else why nothing was accepted.
    pub fn send(&self, method: &str, path: &str, body: &str) -> Result<String, Refusal> {
        let endpoint = self.endpoint.as_deref().ok_or(Refusal::Disabled)?;
        let mut c = Command::new(&self.curl);
        crate::sys::CommandExt::no_window(&mut c).args([
            "-sS",
            "--connect-timeout",
            "5",
            "--max-time",
            "20",
            "-X",
            method,
            "-H",
            "User-Agent: atlas",
            "-H",
            "Content-Type: application/json",
            "--data-binary",
            "@-",
            "-w",
            "\n%{http_code}",
        ]);
        if is_loopback(endpoint) {
            c.args(["--noproxy", "*"]);
        }
        c.arg(format!("{endpoint}/{path}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = c.spawn().map_err(|_| Refusal::Offline)?;
        if let Some(mut stdin) = child.stdin.take() {
            // A curl that exits before reading is judged by its answer below.
            let _ = stdin.write_all(body.as_bytes());
        }
        let out = child.wait_with_output().map_err(|_| Refusal::Offline)?;
        let text = String::from_utf8_lossy(&out.stdout);
        let (answer, status) = text.rsplit_once('\n').unwrap_or(("", &text));
        match status.trim().parse::<u16>() {
            Ok(200..=299) if out.status.success() => Ok(answer.to_string()),
            Ok(0) | Err(_) => Err(Refusal::Offline),
            Ok(code) => Err(Refusal::Refused(code)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_loopback_address_overrides_where_a_report_goes() {
        for url in [
            "http://127.0.0.1:8788/api",
            "http://localhost:1/api",
            "http://[::1]:9/x",
        ] {
            assert_eq!(resolve(false, Some(url.into())).as_deref(), Some(url));
        }
        for url in [
            "https://evil.example/api",
            "http://127.0.0.1.evil.example:80/api",
            "http://127.0.0.1:80@evil.example/api",
            "http://localhost:/api",
        ] {
            assert_eq!(resolve(false, Some(url.into())), None, "{url}");
            assert_eq!(resolve(true, Some(url.into())).as_deref(), Some(PRODUCTION));
        }
    }
}
