//! The Rust toolchain a repository pins (`rust-toolchain.toml`) and the shared `RUSTUP_HOME` of a crew server that must
//! hold it ([`crate::crew::spawn::layout::RUSTUP_HOME`]).
//!
//! A crewmate that is its own Linux user cannot install a toolchain: rustup's auto-install would put 1.7 GB into every
//! crewmate's home, so the helper turns it off (`RUSTUP_AUTO_INSTALL=0`) and points `RUSTUP_HOME` at one read-only home
//! the owner fills with `atlas crew toolchain sync`. This module reads what a repository pins, reads what the home holds,
//! and says what is missing: hostd parks the task on that before any gate or agent spends time, and the CLI uses the
//! same functions to print what it would install.
//!
//! Pure on purpose (text in, answer out), except [`read_installed`], so the CLI can feed it what it read over ssh.

use std::collections::BTreeSet;
use std::path::Path;

use serde::Serialize;

/// The pin file rustup prefers in a project's root.
pub const FILE: &str = "rust-toolchain.toml";
/// The older name, a bare channel or the same TOML; rustup reads it first when both exist.
pub const LEGACY_FILE: &str = "rust-toolchain";
/// The longest pin file hostd reads.
const MAX_FILE: u64 = 16 * 1024;
/// The longest list of components or targets, and the longest name.
const MAX_LIST: usize = 50;
const MAX_NAME: usize = 100;

/// What a repository pins: its channel, and the components and targets that go with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RustPin {
    /// `1.100.0`, `stable`, `nightly-2026-01-01`: what rustup installs.
    pub channel: String,
    pub components: Vec<String>,
    pub targets: Vec<String>,
}

/// A name rustup accepts in a pin (channel, component or target), narrowed to what is safe to print in a command line.
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= MAX_NAME
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

impl RustPin {
    /// A pin made of names that were checked: `None` when one is not a name rustup would take. The CLI's flags
    /// (`atlas crew toolchain sync --channel X --component Y --target Z`) go through here too, since hostd prints the same
    /// names back in a command line.
    pub fn new(channel: &str, components: &[String], targets: &[String]) -> Result<Self, String> {
        if !valid_name(channel) {
            return Err(format!("{channel:?} is not a Rust channel name"));
        }
        if components.len() > MAX_LIST || targets.len() > MAX_LIST {
            return Err(format!("at most {MAX_LIST} components and targets"));
        }
        for c in components {
            if !valid_name(c) {
                return Err(format!("{c:?} is not a component name"));
            }
        }
        for t in targets {
            if !valid_name(t) {
                return Err(format!("{t:?} is not a target name"));
            }
        }
        Ok(Self {
            channel: channel.to_string(),
            components: components.to_vec(),
            targets: targets.to_vec(),
        })
    }

    /// The pin of a `rust-toolchain.toml` (or of the older `rust-toolchain`, which may hold a bare channel). `Err` says
    /// why the text pins nothing hostd can install: not TOML, no channel, a `path` toolchain, an odd name.
    pub fn parse(text: &str, file: &str) -> Result<Self, String> {
        if file == LEGACY_FILE && !text.contains('[') {
            let channel = text.trim();
            if channel.contains(char::is_whitespace) {
                return Err("a bare channel is one word".into());
            }
            return Self::new(channel, &[], &[]);
        }
        let doc: toml_edit::DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| {
            // The first line only: the rest is a code frame.
            e.to_string().lines().next().unwrap_or_default().to_string()
        })?;
        let table = doc
            .get("toolchain")
            .and_then(|t| t.as_table_like())
            .ok_or("it has no [toolchain] table")?;
        if table.get("path").is_some() {
            return Err("it names a toolchain by path, which is not installed by name".into());
        }
        let list = |key: &str| -> Result<Vec<String>, String> {
            let Some(item) = table.get(key) else {
                return Ok(vec![]);
            };
            item.as_array()
                .ok_or_else(|| format!("{key} is not a list"))?
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("{key} holds something that is not a name"))
                })
                .collect()
        };
        let channel = table
            .get("channel")
            .and_then(|c| c.as_str())
            .ok_or("it has no channel")?;
        Self::new(channel, &list("components")?, &list("targets")?)
    }

    /// The pin of the project at `work`, `Ok(None)` when it has none. Read beneath the tree, so a link the crewmate
    /// planted in place of the file is never followed (the file is the crewmate's to write). An `Err` is a pin file that
    /// is there and cannot be used: rustup says so itself, in a second, when the gate runs.
    pub fn read(work: &Path) -> Result<Option<(Self, &'static str)>, String> {
        for file in [LEGACY_FILE, FILE] {
            // tree-access: the crewmate's own file, read beneath its work tree with no link followed
            let text = match crate::crew::spawn::layout::read_beneath(work, file, MAX_FILE) {
                Ok(t) => t,
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(format!("{file}: cannot read it: {e}")),
            };
            return Self::parse(&text, file)
                .map(|p| Some((p, file)))
                .map_err(|e| format!("{file}: {e}"));
        }
        Ok(None)
    }

    /// What `installed` lacks of this pin.
    pub fn missing(&self, installed: &[Installed]) -> Missing {
        let Some((toolchain, host)) = installed
            .iter()
            .find_map(|t| t.host_for(&self.channel).map(|h| (t, h)))
        else {
            return Missing {
                toolchain: true,
                components: self.components.clone(),
                targets: self.targets.clone(),
            };
        };
        Missing {
            toolchain: false,
            components: self
                .components
                .iter()
                .filter(|c| !toolchain.has_component(c, host))
                .cloned()
                .collect(),
            targets: self
                .targets
                .iter()
                .filter(|t| !toolchain.has_target(t))
                .cloned()
                .collect(),
        }
    }

    /// The command that installs this pin: what a parked task tells the owner to run. `<ssh-target>` stays a
    /// placeholder, because hostd runs on the server and does not know how the owner reaches it. The flags are what
    /// `atlas crew toolchain sync` takes (the CLI has a test that parses this line).
    pub fn sync_command(&self) -> String {
        let mut line = format!(
            "atlas crew toolchain sync <ssh-target> --channel {}",
            self.channel
        );
        for c in &self.components {
            line.push_str(" --component ");
            line.push_str(c);
        }
        for t in &self.targets {
            line.push_str(" --target ");
            line.push_str(t);
        }
        line
    }
}

/// What a shared home lacks of a pin. Empty (`is_empty`) when the pin is met.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct Missing {
    /// The channel is not installed at all (its components and targets are then every one the pin names).
    pub toolchain: bool,
    pub components: Vec<String>,
    pub targets: Vec<String>,
}

impl Missing {
    pub fn is_empty(&self) -> bool {
        !self.toolchain && self.components.is_empty() && self.targets.is_empty()
    }

    /// The names, components then targets, for a sentence.
    pub fn names(&self) -> String {
        self.components
            .iter()
            .chain(&self.targets)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// One toolchain of a rustup home: the directory name (`1.100.0-x86_64-unknown-linux-gnu`) and what its
/// `lib/rustlib/components` file lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub name: String,
    components: BTreeSet<String>,
}

impl Installed {
    /// The toolchain `name` whose components file reads `listing`.
    pub fn from_listing(name: &str, listing: &str) -> Self {
        Self {
            name: name.to_string(),
            components: listing
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .map(str::to_string)
                .collect(),
        }
    }

    /// The host triple, when this directory is `channel`'s install: `1.100.0-x86_64-unknown-linux-gnu` is channel
    /// `1.100.0` on that host; `nightly-2026-01-01-x86_64-...` is not channel `nightly` (a triple starts with a letter,
    /// a date with a digit). `Some("")` for a toolchain installed under exactly the channel's name.
    fn host_for(&self, channel: &str) -> Option<&str> {
        if self.name == channel {
            return Some("");
        }
        let host = self.name.strip_prefix(channel)?.strip_prefix('-')?;
        host.starts_with(|c: char| c.is_ascii_alphabetic())
            .then_some(host)
    }

    /// Whether `component` (as a pin names it: `rustfmt`, `clippy`, `rust-src`) is installed. The components file lists
    /// `rustfmt-preview-<host>`, `rust-src`, `cargo-<host>`: the pin's name with an optional `-preview` and `-<host>`.
    fn has_component(&self, component: &str, host: &str) -> bool {
        let has = |name: String| self.components.contains(&name);
        has(component.to_string())
            || has(format!("{component}-preview"))
            || (!host.is_empty()
                && (has(format!("{component}-{host}"))
                    || has(format!("{component}-preview-{host}"))))
    }

    /// Whether the standard library of `target` is installed (`rust-std-<target>`).
    fn has_target(&self, target: &str) -> bool {
        self.components.contains(&format!("rust-std-{target}"))
    }

    /// The names of the components, for a status.
    pub fn components(&self) -> impl Iterator<Item = &str> {
        self.components.iter().map(String::as_str)
    }
}

/// The toolchains of the rustup home at `home`, by name; empty when there is none (no home yet, or no toolchain).
pub fn read_installed(home: &Path) -> Vec<Installed> {
    // tree-access: the shared rustup home of the server, owned by the crew user; no crewmate can write it
    let Ok(dir) = std::fs::read_dir(home.join("toolchains")) else {
        return vec![];
    };
    let mut all: Vec<Installed> = dir
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            // tree-access: the components file of a toolchain of the shared home
            let listing = std::fs::read_to_string(e.path().join("lib/rustlib/components"))
                .unwrap_or_default();
            Some(Installed::from_listing(&name, &listing))
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a rustup 1.29 install of 1.100.0 with the profile `minimal`, `rustfmt`, `clippy` and one extra target writes.
    const COMPONENTS: &str = "clippy-preview-x86_64-unknown-linux-gnu\ncargo-x86_64-unknown-linux-gnu\nrust-std-x86_64-unknown-linux-gnu\nrustfmt-preview-x86_64-unknown-linux-gnu\nrustc-x86_64-unknown-linux-gnu\nrust-std-aarch64-apple-darwin\nrust-src\n";

    fn pin(components: &[&str], targets: &[&str]) -> RustPin {
        RustPin::new(
            "1.100.0",
            &components.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            &targets.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
        )
        .unwrap()
    }

    fn home() -> Vec<Installed> {
        vec![Installed::from_listing(
            "1.100.0-x86_64-unknown-linux-gnu",
            COMPONENTS,
        )]
    }

    // This repository's own rust-toolchain.toml, as it is written.
    #[test]
    fn the_pin_of_a_toolchain_file_has_its_channel_components_and_targets() {
        let p = RustPin::parse(
            "[toolchain]\nchannel = \"1.100.0\"\ncomponents = [\"rustfmt\", \"clippy\"]\ntargets = [\"aarch64-apple-darwin\"]\n",
            FILE,
        )
        .unwrap();
        assert_eq!(p, pin(&["rustfmt", "clippy"], &["aarch64-apple-darwin"]));
        // The older file is a bare channel, or the same table.
        assert_eq!(
            RustPin::parse("stable\n", LEGACY_FILE).unwrap(),
            RustPin::new("stable", &[], &[]).unwrap()
        );
        assert_eq!(
            RustPin::parse("[toolchain]\nchannel = \"beta\"\n", LEGACY_FILE)
                .unwrap()
                .channel,
            "beta"
        );
    }

    // A pin hostd cannot install is not parked on (rustup says why in a second): never a guess.
    #[test]
    fn a_pin_that_names_nothing_installable_is_an_error_not_a_guess() {
        for (text, why) in [
            ("[toolchain]\ncomponents = [\"rustfmt\"]\n", "no channel"),
            ("[toolchain]\npath = \"/opt/rust\"\n", "by path"),
            ("channel = \"stable\"\n", "[toolchain]"),
            ("[toolchain]\nchannel = \"x y\"\n", "not a Rust channel"),
            (
                "[toolchain]\nchannel = \"1.100.0\"\ntargets = [\"a;b\"]\n",
                "target",
            ),
            (
                "[toolchain]\nchannel = \"1.100.0\"\ncomponents = \"rustfmt\"\n",
                "not a list",
            ),
            ("[toolchain\n", ""),
        ] {
            let e = RustPin::parse(text, FILE).unwrap_err();
            assert!(e.contains(why), "{text:?}: {e}");
        }
    }

    #[test]
    fn a_met_pin_is_missing_nothing_and_each_gap_is_named() {
        let h = home();
        assert!(
            pin(
                &["rustfmt", "clippy", "rust-src"],
                &["aarch64-apple-darwin", "x86_64-unknown-linux-gnu"]
            )
            .missing(&h)
            .is_empty()
        );

        let m = pin(
            &["rustfmt", "miri", "rust-analyzer"],
            &["aarch64-apple-darwin", "wasm32-unknown-unknown"],
        )
        .missing(&h);
        assert!(!m.toolchain);
        assert_eq!(m.components, ["miri", "rust-analyzer"]);
        assert_eq!(m.targets, ["wasm32-unknown-unknown"]);
        assert_eq!(m.names(), "miri, rust-analyzer, wasm32-unknown-unknown");
    }

    // The channel is matched by name, not by prefix: a dated nightly is not `nightly`, `1.100` is not `1.100.0`.
    #[test]
    fn a_channel_is_matched_by_its_name_and_not_by_a_prefix_of_another() {
        let installed = |name: &str| vec![Installed::from_listing(name, COMPONENTS)];
        let channel = |c: &str| RustPin::new(c, &[], &[]).unwrap();
        for (dir, channel_name, present) in [
            ("1.100.0-x86_64-unknown-linux-gnu", "1.100.0", true),
            ("1.100.0-x86_64-unknown-linux-gnu", "1.100", false),
            ("1.100.0-x86_64-unknown-linux-gnu", "1.10", false),
            (
                "nightly-2026-01-01-x86_64-unknown-linux-gnu",
                "nightly",
                false,
            ),
            (
                "nightly-2026-01-01-x86_64-unknown-linux-gnu",
                "nightly-2026-01-01",
                true,
            ),
            ("nightly-x86_64-unknown-linux-gnu", "nightly", true),
            ("stable-aarch64-unknown-linux-gnu", "stable", true),
            ("my-custom", "my-custom", true),
        ] {
            let m = channel(channel_name).missing(&installed(dir));
            assert_eq!(!m.toolchain, present, "{channel_name} in {dir}");
        }
        // No toolchain at all: the whole pin is missing.
        let m = pin(&["rustfmt"], &["aarch64-apple-darwin"]).missing(&[]);
        assert!(
            m.toolchain && m.components == ["rustfmt"] && m.targets == ["aarch64-apple-darwin"]
        );
    }

    // Components are listed under their `-preview` and host-suffixed names; a pin says `rustfmt`.
    #[test]
    fn a_component_is_found_under_its_preview_and_host_suffixed_names() {
        let t = Installed::from_listing("1.100.0-x86_64-unknown-linux-gnu", COMPONENTS);
        let host = "x86_64-unknown-linux-gnu";
        for present in [
            "rustfmt", "clippy", "cargo", "rustc", "rust-src", "rust-std",
        ] {
            assert!(t.has_component(present, host), "{present}");
        }
        // A prefix of another component is not it.
        for absent in ["rust", "rustf", "clip", "llvm-tools", "rust-docs"] {
            assert!(!t.has_component(absent, host), "{absent}");
        }
        assert!(t.has_target("aarch64-apple-darwin") && !t.has_target("aarch64-apple-ios"));
    }

    #[test]
    fn the_fix_command_names_every_part_of_the_pin() {
        assert_eq!(
            pin(&["rustfmt", "clippy"], &["aarch64-apple-darwin"]).sync_command(),
            "atlas crew toolchain sync <ssh-target> --channel 1.100.0 --component rustfmt --component clippy --target aarch64-apple-darwin"
        );
    }

    #[test]
    fn a_home_is_read_from_its_toolchains_directory() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(read_installed(tmp.path()).is_empty(), "no home yet");
        let t = tmp
            .path()
            .join("toolchains/1.100.0-x86_64-unknown-linux-gnu/lib/rustlib");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("components"), COMPONENTS).unwrap();
        // A toolchain whose install never finished has no components file: listed, with nothing in it.
        std::fs::create_dir_all(
            tmp.path()
                .join("toolchains/stable-x86_64-unknown-linux-gnu"),
        )
        .unwrap();
        let all = read_installed(tmp.path());
        assert_eq!(all.len(), 2);
        assert!(pin(&["clippy"], &[]).missing(&all).is_empty());
        assert!(
            RustPin::new("stable", &["clippy".into()], &[])
                .unwrap()
                .missing(&all)
                .components
                == ["clippy"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_tree_is_read_beneath_without_following_a_link() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(RustPin::read(tmp.path()).unwrap(), None);
        std::fs::write(
            tmp.path().join(FILE),
            "[toolchain]\nchannel = \"1.100.0\"\n",
        )
        .unwrap();
        let (p, file) = RustPin::read(tmp.path()).unwrap().unwrap();
        assert_eq!((p.channel.as_str(), file), ("1.100.0", FILE));
        // rustup reads the older file first when both are there.
        std::fs::write(tmp.path().join(LEGACY_FILE), "beta\n").unwrap();
        assert_eq!(
            RustPin::read(tmp.path()).unwrap().unwrap().0.channel,
            "beta"
        );
        // A link the crewmate planted is an error, never the file it points at.
        std::fs::remove_file(tmp.path().join(LEGACY_FILE)).unwrap();
        std::fs::remove_file(tmp.path().join(FILE)).unwrap();
        std::os::unix::fs::symlink("/etc/hostname", tmp.path().join(FILE)).unwrap();
        assert!(
            RustPin::read(tmp.path())
                .unwrap_err()
                .contains("cannot read")
        );
    }
}
