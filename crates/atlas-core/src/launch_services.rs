//! macOS Launch Services: the registry of app bundles behind Spotlight, the Dock and "Open With". Atlas registers the
//! app it installs, and removes what is left of an `Atlas.app` that no longer exists (`atlas doctor --hygiene --fix`).

use std::path::{Path, PathBuf};

const LSREGISTER: &str = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";

fn lsregister(args: &[&std::ffi::OsStr]) -> std::io::Result<std::process::Output> {
    std::process::Command::new(LSREGISTER).args(args).output()
}

/// Make Spotlight and the Dock pick up the bundle at `app`.
pub fn register(app: &Path) {
    let _ = lsregister(&["-f".as_ref(), app.as_os_str()]);
}

/// Forget the bundle registered at `app`. True when `lsregister` said it did.
pub fn unregister(app: &Path) -> bool {
    lsregister(&["-u".as_ref(), app.as_os_str()]).is_ok_and(|o| o.status.success())
}

/// What is registered now, as `lsregister -dump` prints it. Empty when it cannot be asked.
pub fn dump() -> String {
    lsregister(&["-dump".as_ref()])
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

/// The registered `Atlas.app` bundles of a dump whose path no longer `exists`. No other app, whatever its state.
pub fn missing_atlas_apps(dump: &str, exists: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
    let paths: std::collections::BTreeSet<&Path> = dump
        .lines()
        .filter_map(|l| l.strip_prefix("path:"))
        // ` (0x241c)`, the record's id, follows the path.
        .map(|p| {
            Path::new(
                p.trim()
                    .rsplit_once(" (0x")
                    .map_or(p.trim(), |(path, _)| path),
            )
        })
        .filter(|p| p.file_name().is_some_and(|n| n == "Atlas.app") && !exists(p))
        .collect();
    paths.into_iter().map(Path::to_path_buf).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shape of `lsregister -dump`: records between dashed lines, `path:` carrying the record's id.
    const DUMP: &str = "\
--------------------------------------------------------------------------------
bundle id:                  Atlas (0x1480)
path:                       /Applications/Atlas.app (0x241c)
identifier:                 br.com.codeatlas.atlas
--------------------------------------------------------------------------------
path:                       /private/var/folders/xy/T/.tmpAb12/Applications/Atlas.app (0x2430)
--------------------------------------------------------------------------------
path:                       /Users/u/Library/Daemon Containers/EF/Caches/br.com.codeatlas.atlas.mobile-1.0.2/Atlas.app (0x1548)
--------------------------------------------------------------------------------
path:                       /private/var/folders/xy/T/.tmpAb12/Applications/Atlas.app (0x2434)
--------------------------------------------------------------------------------
path:                       /Applications/ChatGPT Atlas.app (0x2500)
--------------------------------------------------------------------------------
path:                       /Volumes/gone/Other.app (0x2504)
--------------------------------------------------------------------------------
path:                       /tmp/gone/Atlas.app/Contents/Library/Helper.app (0x2508)
directory:                  /tmp/gone/Atlas.app
";

    #[test]
    fn only_atlas_app_bundles_that_are_gone_are_picked_and_each_once() {
        let there = ["/Applications/Atlas.app"];
        let found = missing_atlas_apps(DUMP, |p| there.iter().any(|t| p == Path::new(t)));
        assert_eq!(
            found,
            [
                PathBuf::from(
                    "/Users/u/Library/Daemon Containers/EF/Caches/br.com.codeatlas.atlas.mobile-1.0.2/Atlas.app"
                ),
                PathBuf::from("/private/var/folders/xy/T/.tmpAb12/Applications/Atlas.app"),
            ]
        );
    }
}
