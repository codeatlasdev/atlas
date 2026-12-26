//! What `atlas crew browsers install` runs as root: `apt-get install` of the system libraries and fonts the capture
//! browser needs. The lists are written here, one per Linux release: nothing a download says is ever run as root.

/// How long `apt-get` waits for another apt or dpkg (unattended-upgrades runs one on a fresh server for minutes) to give up
/// its lock, instead of failing at once with "Could not get lock".
const LOCK_WAIT: &str = "-o DPkg::Lock::Timeout=600";

/// Prints what [`packages`] reads, e.g. `ubuntu 24.04`.
pub const RELEASE_SCRIPT: &str = ". /etc/os-release && echo \"$ID $VERSION_ID\"";

/// What downloading and unpacking the browser needs, and its fonts (text in any script, and emoji).
const TOOLS_AND_FONTS: &[&str] = &[
    "ca-certificates",
    "curl",
    "unzip",
    "fonts-freefont-ttf",
    "fonts-ipafont-gothic",
    "fonts-liberation",
    "fonts-noto-color-emoji",
    "fonts-tlwg-loma-otf",
    "fonts-unifont",
    "fonts-wqy-zenhei",
    "libfontconfig1",
    "libfreetype6",
];

/// The libraries of `chrome-headless-shell` that have the same name on every supported release.
const LIBRARIES: &[&str] = &[
    "libcairo2",
    "libdbus-1-3",
    "libdrm2",
    "libgbm1",
    "libnspr4",
    "libnss3",
    "libpango-1.0-0",
    "libx11-6",
    "libxcb1",
    "libxcomposite1",
    "libxdamage1",
    "libxext6",
    "libxfixes3",
    "libxkbcommon0",
    "libxrandr2",
];

/// The ones Ubuntu 24.04 and Debian 13 renamed with `t64`.
const BEFORE_T64: &[&str] = &[
    "libasound2",
    "libatk-bridge2.0-0",
    "libatk1.0-0",
    "libatspi2.0-0",
    "libcups2",
    "libglib2.0-0",
];
const T64: &[&str] = &[
    "libasound2t64",
    "libatk-bridge2.0-0t64",
    "libatk1.0-0t64",
    "libatspi2.0-0t64",
    "libcups2t64",
    "libglib2.0-0t64",
];

/// What to install on `release` (as [`RELEASE_SCRIPT`] prints it), or `None` for a release with no list.
pub fn packages(release: &str) -> Option<Vec<&'static str>> {
    let known = atlas_core::crew::server_support()
        .browser_releases
        .iter()
        .find(|r| r.id == release)?;
    let renamed = if known.t64 { T64 } else { BEFORE_T64 };
    Some([TOOLS_AND_FONTS, LIBRARIES, renamed].concat())
}

/// The root command that refreshes the package index: a server whose index is empty (a fresh image, `apt-get clean`)
/// answers "Unable to locate package" for every one.
pub fn update_script() -> String {
    format!("sudo apt-get {LOCK_WAIT} update")
}

/// The one root command: refresh the package index, then install exactly `names` (this file's own, or a caller's
/// literals).
pub fn root_script(names: &[&str]) -> String {
    format!(
        "sudo apt-get {LOCK_WAIT} update && sudo apt-get {LOCK_WAIT} install -y --no-install-recommends {}",
        names.join(" ")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // Each supported release gets the names that release has: `apt-get install libasound2` fails on Ubuntu 24.04 (a
    // virtual package), and the t64 names do not exist before it.
    #[test]
    fn each_release_gets_its_own_library_names_and_an_unknown_one_gets_none() {
        let old = packages("ubuntu 22.04").unwrap();
        let new = packages("ubuntu 24.04").unwrap();
        assert!(old.contains(&"libasound2") && !old.iter().any(|p| p.ends_with("t64")));
        assert!(new.contains(&"libasound2t64") && !new.contains(&"libasound2"));
        for list in [&old, &new] {
            assert!(list.contains(&"libnss3") && list.contains(&"unzip"));
        }
        assert_eq!(packages("debian 12"), Some(old));
        assert_eq!(packages("debian 13"), Some(new));
        assert_eq!(packages("fedora 42"), None);
        assert_eq!(packages(""), None);
    }

    // Atlas Desktop shows the releases of `crew-server.json` before an install: exactly those get the libraries.
    #[test]
    fn the_releases_with_libraries_are_the_ones_the_support_file_lists() {
        let listed = &atlas_core::crew::server_support().browser_releases;
        assert!(!listed.is_empty());
        for r in listed {
            assert!(packages(&r.id).is_some(), "{}", r.id);
        }
        for other in ["ubuntu 20.04", "ubuntu 25.10", "debian 11", "fedora 42"] {
            assert!(!listed.iter().any(|r| r.id == other));
            assert_eq!(packages(other), None, "{other}");
        }
    }

    // The root command is two apt-get runs and package names: every name in the lists is one shell word.
    #[test]
    fn the_root_command_is_apt_get_and_package_names_only() {
        for release in ["ubuntu 22.04", "ubuntu 24.04", "ubuntu 26.04", "debian 12"] {
            let names = packages(release).unwrap();
            let s = root_script(&names);
            let (update, install) = s.split_once(" && ").unwrap();
            assert_eq!(update, update_script());
            let words: Vec<&str> = install.split(' ').collect();
            assert_eq!(words.len() - 7, names.len(), "one word per package");
            assert!(
                words[7..].iter().all(|w| {
                    !w.starts_with('-')
                        && w.bytes().all(|b| {
                            b.is_ascii_lowercase() || b.is_ascii_digit() || b".+-".contains(&b)
                        })
                }),
                "{s}"
            );
            assert_eq!(s.matches("sudo").count(), 2);
        }
    }
}
