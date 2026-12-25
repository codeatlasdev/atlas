//! The tools a language server needs and Atlas does not download (Go, curl): how this system installs them.

use crate::install::{Failure, extra_bin_dirs, which_in};

/// A tool a language server needs and Atlas does not download: its package name in each package manager.
struct Tool {
    /// Where to get it by hand, offered when no known package manager is found.
    page: &'static str,
    winget: &'static str,
    apt: &'static str,
    dnf: &'static str,
    other: &'static str,
}

const GO: Tool = Tool {
    page: "https://go.dev/dl/",
    winget: "GoLang.Go",
    apt: "golang-go",
    dnf: "golang",
    other: "go",
};
const CURL: Tool = Tool {
    page: "https://curl.se/download.html",
    winget: "cURL.cURL",
    apt: "curl",
    dnf: "curl",
    other: "curl",
};

/// Whether the package manager `name` is on this system.
fn has_program(name: &str) -> bool {
    which_in(name, &extra_bin_dirs()).is_some()
}

/// The command that installs `tool` with a package manager of this system; `None` when none of them is there.
fn install_command(tool: &Tool, os: &str, has: &dyn Fn(&str) -> bool) -> Option<String> {
    let managers: &[(&str, &str, &str)] = match os {
        "windows" => &[("winget", "winget install --id", tool.winget)],
        "macos" => &[
            ("brew", "brew install", tool.other),
            ("port", "sudo port install", tool.other),
        ],
        _ => &[
            ("apt-get", "sudo apt-get install", tool.apt),
            ("dnf", "sudo dnf install", tool.dnf),
            ("pacman", "sudo pacman -S", tool.other),
            ("zypper", "sudo zypper install", tool.other),
            ("apk", "sudo apk add", tool.other),
            ("brew", "brew install", tool.other),
        ],
    };
    managers
        .iter()
        .find(|(name, ..)| has(name))
        .map(|(_, install, package)| format!("{install} {package}"))
}

/// The failure with the way to get `tool`: this system's command, else its download page in `args.url`.
fn with_fix(
    mut f: Failure,
    server: &str,
    tool: &Tool,
    os: &str,
    has: &dyn Fn(&str) -> bool,
) -> Failure {
    f.command = install_command(tool, os, has);
    let args = match f.command {
        Some(_) => serde_json::json!({"server": server}),
        None => serde_json::json!({"server": server, "url": tool.page}),
    };
    f.with_args(args)
}

pub(crate) fn no_curl(server: &str, os: &str, has: &dyn Fn(&str) -> bool) -> Failure {
    let f = Failure::new(
        "no_curl",
        format!("Could not download {server}: curl is missing"),
    )
    .hint("Atlas downloads language servers with curl. Install it and open the file again.");
    with_fix(f, server, &CURL, os, has)
}

pub(crate) fn no_go(server: &str) -> Failure {
    no_go_on(server, std::env::consts::OS, &has_program)
}

pub(crate) fn no_curl_here(server: &str) -> Failure {
    no_curl(server, std::env::consts::OS, &has_program)
}

pub(crate) fn no_go_on(server: &str, os: &str, has: &dyn Fn(&str) -> bool) -> Failure {
    let f = Failure::new(
        "no_go",
        format!("{server} is not installed and `go` was not found to compile it"),
    )
    .hint(format!(
        "Install Go, then open the file again. Atlas compiles {server} with it."
    ));
    with_fix(f, server, &GO, os, has)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The card offered `brew install go` on every system (L4-068): the command is of a package manager that is
    /// there, and with none a download page instead of a made-up command.
    #[test]
    fn a_missing_toolchain_gets_this_systems_command_or_a_download_page() {
        let cases: [(&str, &[&str], Option<&str>); 9] = [
            ("macos", &["brew"], Some("brew install go")),
            ("macos", &["port"], Some("sudo port install go")),
            (
                "linux",
                &["apt-get", "brew"],
                Some("sudo apt-get install golang-go"),
            ),
            ("linux", &["dnf"], Some("sudo dnf install golang")),
            ("linux", &["pacman"], Some("sudo pacman -S go")),
            ("linux", &["apk"], Some("sudo apk add go")),
            (
                "windows",
                &["winget"],
                Some("winget install --id GoLang.Go"),
            ),
            ("windows", &["brew"], None),
            ("linux", &[], None),
        ];
        for (os, on_path, command) in cases {
            let f = no_go_on("gopls", os, &|p| on_path.contains(&p));
            assert_eq!(f.command.as_deref(), command, "{os} {on_path:?}");
            let page = command
                .is_none()
                .then(|| serde_json::json!("https://go.dev/dl/"));
            assert_eq!(f.arg("url"), page.as_ref(), "{os} {on_path:?}");
        }
        let curl = no_curl("rust-analyzer", "windows", &|p| p == "winget");
        assert_eq!(
            curl.command.as_deref(),
            Some("winget install --id cURL.cURL")
        );
    }
}
