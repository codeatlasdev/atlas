//! What `atlas init` reads about a workspace's local infrastructure: a package whose dev script only brings up compose
//! is not an app but the project's `infra`, and the ports the env examples name are the ones the apps expect.

use std::collections::BTreeMap;
use std::path::Path;

use super::project::{DetectedService, ProjectDetection};
use super::workspaces::Package;

/// The compose file a script brings up (`docker compose [-f <file>] up`), relative to the package's folder.
fn compose_up(dir: &Path, script: &str) -> Option<String> {
    let mut words = script.split_whitespace();
    match words.next()? {
        "docker-compose" => {}
        "docker" if words.next() == Some("compose") => {}
        _ => return None,
    }
    let mut file = None;
    loop {
        match words.next()? {
            "-f" | "--file" => file = Some(words.next()?.to_string()),
            "up" => break,
            _ => {}
        }
    }
    file.or_else(|| {
        super::project::COMPOSE_NAMES
            .iter()
            .find(|f| dir.join(f).is_file())
            .map(|f| (*f).to_string())
    })
}

/// Takes the packages that only bring up compose out of `packages`; the first one's file is the project's infra.
pub(super) fn split(
    root: &Path,
    packages: Vec<Package>,
    detection: &mut ProjectDetection,
) -> Vec<Package> {
    packages
        .into_iter()
        .filter(|p| {
            let dir = root.join(&p.dir);
            let Some(file) = compose_up(&dir, &p.command) else {
                return true;
            };
            if detection.infra_compose.is_none() && dir.join(&file).is_file() {
                detection.infra_compose = Some(format!("{}/{file}", p.dir));
            }
            false
        })
        .collect()
}

/// The services of a compose file that publish a port, as `(name, host port)`.
fn published(text: &str) -> Vec<(String, u16)> {
    let Ok(doc) = serde_norway::from_str::<serde_norway::Value>(text) else {
        return Vec::new();
    };
    let Some(services) = doc.get("services").and_then(|s| s.as_mapping()) else {
        return Vec::new();
    };
    services
        .iter()
        .filter_map(|(name, def)| {
            let port = def
                .get("ports")?
                .as_sequence()?
                .iter()
                .find_map(host_port)?;
            Some((name.as_str()?.to_string(), port))
        })
        .collect()
}

/// `"5432:5432"`, `"127.0.0.1:6390:6379"`, `"${PG_PORT:-5544}:5432"` and `{ published: 5544 }`. A container port alone
/// is published on a random one: nothing to wait on.
fn host_port(entry: &serde_norway::Value) -> Option<u16> {
    if let Some(published) = entry.get("published") {
        return published
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .or_else(|| with_defaults(published.as_str()?).parse().ok());
    }
    let text = with_defaults(entry.as_str()?);
    let (host, _) = text.rsplit_once(':')?;
    host.rsplit(':').next()?.parse().ok()
}

/// `${NAME:-5544}` and `${NAME-5544}` as their default.
fn with_defaults(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("${") {
        let Some((inner, tail)) = after.split_once('}') else {
            break;
        };
        out.push_str(before);
        out.push_str(inner.split_once('-').map_or("", |(_, default)| default));
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The command-less services `atlas dev` waits on, ahead of the apps.
pub(super) fn add_services(root: &Path, detection: &mut ProjectDetection) {
    let Some(file) = &detection.infra_compose else {
        return;
    };
    let text = std::fs::read_to_string(root.join(file)).unwrap_or_default();
    let infra: Vec<DetectedService> = published(&text)
        .into_iter()
        .filter(|(name, _)| detection.services.iter().all(|s| &s.name != name))
        .map(|(name, port)| DetectedService {
            name,
            command: String::new(),
            port: Some(port),
            dir: None,
            env: BTreeMap::new(),
            reason: format!("{file} publishes port {port}"),
        })
        .collect();
    detection.services.splice(0..0, infra);
}

/// The `KEY=value` lines of the folder's env example.
pub(super) fn env_example(dir: &Path) -> Vec<(String, String)> {
    let text = [".env.example", ".env.sample"]
        .iter()
        .find_map(|f| std::fs::read_to_string(dir.join(f)).ok())
        .unwrap_or_default();
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| {
            let k = k.trim().trim_start_matches("export ").trim();
            (k.to_string(), v.trim().trim_matches('"').to_string())
        })
        .filter(|(k, _)| !k.is_empty() && !k.starts_with('#'))
        .collect()
}

fn value<'a>(env: &'a [(String, String)], key: &str) -> Option<&'a str> {
    env.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// The port of a URL on this machine.
fn local_port(url: &str) -> Option<u16> {
    let rest = url
        .strip_prefix("http://localhost:")
        .or_else(|| url.strip_prefix("http://127.0.0.1:"))?;
    rest.split(['/', ',']).next()?.parse().ok()
}

/// Fixes the ports the env examples name: a package's own `PORT`; the root's `<SERVICE>_URL` on localhost, `APP_URL`
/// for the primary; and the root's `PORT` when exactly one app is not a frontend. Without it `port: auto` moves an app
/// away from the address the others call it on.
pub(super) fn fixed_ports(
    root: &Path,
    frontends: &[String],
    primary: Option<&str>,
    detection: &mut ProjectDetection,
) {
    let root_env = env_example(root);
    let backends = detection
        .services
        .iter()
        .filter(|s| !frontends.contains(&s.name))
        .count();
    for svc in &mut detection.services {
        if svc.port.is_some() {
            continue;
        }
        let own = svc.dir.as_ref().and_then(|dir| {
            let env = env_example(&root.join(dir));
            env.iter().find(|(k, _)| k == "PORT")?.1.parse().ok()
        });
        let upper = svc.name.to_ascii_uppercase().replace('-', "_");
        let named = || value(&root_env, &format!("{upper}_URL")).and_then(local_port);
        let app = || {
            let url = value(&root_env, "APP_URL").filter(|_| primary == Some(svc.name.as_str()))?;
            local_port(url)
        };
        let only_backend = || {
            let port = value(&root_env, "PORT")
                .filter(|_| backends == 1 && !frontends.contains(&svc.name))?;
            port.parse().ok()
        };
        svc.port = own.or_else(named).or_else(app).or_else(only_backend);
    }
}
