//! What an agent instance takes from the user's own app (how it looks, by an allow list) and what stays of the
//! instance after it (its logs).

use std::path::{Path, PathBuf};

use anyhow::Result;

use super::{Session, create_private_dir, is_ours, my_uid};

/// The keys of `settings.json` that only say how the app looks and behaves. A key that is not here, today's or one a
/// later version adds, stays out of a scratch instance.
const DISPLAY_SETTINGS: [&str; 7] = [
    "theme",
    "terminal",
    "sounds",
    "dock",
    "project_panel",
    "onboarding",
    "ghosttyThemeOffer",
];

/// `--scratch`: seed the instance's HOME with how the user's app looks, and nothing that names a server, a project,
/// an account, a token or a command: an allow list, so a new file in `~/.atlas/desktop` is never copied. Returns how
/// many files were written.
pub fn seed_scratch(user_home: &Path, s: &Session) -> Result<usize> {
    let from = user_home.join(".atlas/desktop");
    let to = s.home().join(".atlas/desktop");
    std::fs::create_dir_all(&to)?;
    let mut n = 0;
    if let Ok(raw) = std::fs::read(from.join("settings.json"))
        && let Ok(mut settings) =
            serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&raw)
    {
        settings.retain(|k, _| DISPLAY_SETTINGS.contains(&k.as_str()));
        std::fs::write(
            to.join("settings.json"),
            serde_json::to_vec_pretty(&settings)?,
        )?;
        n += 1;
    }
    match std::fs::copy(from.join("theme-cache.json"), to.join("theme-cache.json")) {
        Ok(_) => n += 1,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(n)
}

/// How many stopped instances keep their logs.
const KEPT_LOGS: usize = 5;

/// Move what `s` logged to `<tmp>/atlas-agent.logs/<name>-<time>`, and drop all but the newest [`KEPT_LOGS`]: what an
/// instance did must still be readable after it is gone. `None` when it wrote no log.
pub(super) fn keep_logs(s: &Session) -> Result<Option<PathBuf>> {
    let logs: Vec<(PathBuf, &str)> = [
        (s.log(), "app.log"),
        (s.hostd().join("hostd.log"), "hostd.log"),
        (s.dir.join("debug.log"), "debug.log"),
        (s.home().join(".atlas/desktop/app.log"), "desktop.log"),
    ]
    .into_iter()
    .filter(|(p, _)| p.is_file())
    .collect();
    let Some(root) = s.dir.parent().filter(|_| !logs.is_empty()) else {
        return Ok(None);
    };
    let all = root.join("atlas-agent.logs");
    match create_private_dir(&all) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e.into()),
        // The temp root is shared: another user's folder of that name gets nothing of ours.
        _ if !is_ours(&all, my_uid()) => return Ok(None),
        _ => {}
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let kept = all.join(format!("{}-{now}", s.name));
    create_private_dir(&kept)?;
    for (from, name) in logs {
        std::fs::rename(from, kept.join(name))?;
    }
    let time = |p: &Path| {
        p.file_name()
            .and_then(|n| n.to_str()?.rsplit('-').next()?.parse::<u128>().ok())
    };
    let mut old: Vec<PathBuf> = std::fs::read_dir(&all)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| time(p).is_some())
        .collect();
    old.sort_by_key(|p| std::cmp::Reverse(time(p)));
    for p in old.into_iter().skip(KEPT_LOGS) {
        std::fs::remove_dir_all(p)?;
    }
    Ok(Some(kept))
}

#[cfg(test)]
mod tests {
    use super::super::{session_in, stop_one};
    use super::*;

    fn walk(dir: &Path) -> Vec<String> {
        let mut out = vec![];
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push(p.strip_prefix(dir).unwrap().to_string_lossy().into_owned());
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn scratch_without_a_user_config_is_an_empty_home_not_an_error() {
        let user = tempfile::tempdir().unwrap();
        let root = tempfile::tempdir().unwrap();
        let s = session_in(root.path(), "a1").unwrap();
        assert_eq!(seed_scratch(user.path(), &s).unwrap(), 0);
        assert!(s.home().join(".atlas/desktop").is_dir());
    }

    #[test]
    fn scratch_copies_only_what_is_display_and_nothing_it_does_not_know() {
        let user = tempfile::tempdir().unwrap();
        let from = user.path().join(".atlas/desktop");
        std::fs::create_dir_all(&from).unwrap();
        for f in [
            "crew-servers.json",
            "workspace.json",
            "hook-endpoint.env",
            "known.json",
            "capture-history.json",
            "app.log",
            "projects.json.before-duplicate-fix",
            "added-next-release.json",
            "theme-cache.json",
        ] {
            std::fs::write(from.join(f), "x").unwrap();
        }
        std::fs::write(
            from.join("settings.json"),
            r#"{"theme":{"mode":"dark"},"terminal":{"font_size":13},"sshHosts":["router"],"customAgents":[{"id":"a"}],"updates":{},"addedNextRelease":{"token":"t"}}"#,
        )
        .unwrap();
        let root = tempfile::tempdir().unwrap();
        let s = session_in(root.path(), "a1").unwrap();
        assert_eq!(seed_scratch(user.path(), &s).unwrap(), 2);
        let to = s.home().join(".atlas/desktop");
        assert_eq!(walk(&to), ["settings.json", "theme-cache.json"]);
        let settings: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(to.join("settings.json")).unwrap())
                .unwrap();
        assert_eq!(
            settings,
            serde_json::json!({"theme":{"mode":"dark"},"terminal":{"font_size":13}})
        );
    }

    #[test]
    fn scratch_stop_keeps_the_logs_of_the_last_five_instances() {
        let root = tempfile::tempdir().unwrap();
        for n in 1..=6 {
            let s = session_in(root.path(), &format!("a{n}")).unwrap();
            std::fs::create_dir_all(s.hostd()).unwrap();
            std::fs::write(s.log(), format!("app {n}")).unwrap();
            std::fs::write(s.hostd().join("hostd.log"), "hostd").unwrap();
            stop_one(&s).unwrap();
            assert!(!s.dir.exists());
        }
        let kept = walk(&root.path().join("atlas-agent.logs"));
        let apps: Vec<&String> = kept.iter().filter(|f| f.ends_with("/app.log")).collect();
        assert_eq!(apps.len(), 5, "{kept:?}");
        assert!(!kept.iter().any(|f| f.starts_with("a1-")), "{kept:?}");
        assert_eq!(kept.iter().filter(|f| f.ends_with("/hostd.log")).count(), 5);
    }
}
