//! The one place a service's name becomes a hostname and a URL (#870). Every surface (TUI open key, MCP, status
//! file, desktop, hostd, crew) calls this instead of formatting `localhost:<port>` itself.
//!
//! Hostname: `<service>.<project>.<tld>`; the primary service is `<project>.<tld>`; a linked worktree joins the
//! project label with `--` (`api.shop--coral.localhost`), so a domain cookie on `.shop--coral.localhost` reaches
//! every service of that worktree and never another one. `--` is refused inside service and project labels, so a
//! worktree label can never collide with a service name.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// The TLD while the proxy (#874) is not configured.
pub const DEFAULT_TLD: &str = "localhost";
/// RFC 1035 label limit; three labels plus the TLD stay far under the 253-byte name limit.
const MAX_LABEL: usize = 63;
const WORKTREE_JOIN: &str = "--";

/// `name` as a DNS label: lowercase ASCII letters, digits and single interior `-`; anything else becomes `-`, runs
/// collapse, edges are trimmed; a label longer than 63 bytes keeps a prefix plus a stable 8-hex FNV-1a suffix.
/// `None` when nothing usable is left (`"___"`, `"项目"`).
pub fn label(name: &str) -> Option<String> {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        let c = c.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-');
    if out.is_empty() {
        return None;
    }
    if out.len() <= MAX_LABEL {
        return Some(out.to_string());
    }
    Some(with_hash(out, name))
}

/// `base` cut to fit, then `-` and the 8-hex FNV-1a of `raw`: stable, and different for different `raw`.
fn with_hash(base: &str, raw: &str) -> String {
    let hash = format!("{:08x}", fnv1a(raw.as_bytes()));
    let keep = base[..base.len().min(MAX_LABEL - hash.len() - 1)].trim_end_matches('-');
    if keep.is_empty() {
        hash
    } else {
        format!("{keep}-{hash}")
    }
}

fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

/// The worktree label of a checkout: its directory name when `root` is a linked git worktree (`.git` is a file),
/// `None` for a main checkout. The directory name is what Atlas names its worktrees, and it survives branch
/// switches. `ATLAS_URL_PREFIX` overrides it; set to empty it removes the label.
pub fn worktree_label(root: &Path) -> Option<String> {
    if let Ok(v) = std::env::var("ATLAS_URL_PREFIX") {
        return label(&v);
    }
    if !root.join(".git").is_file() {
        return None;
    }
    // `.` and `..` (the runner of `atlas dev --detach` gets `--dir .`) have no name of their own: the directory's
    // real path does. A path with a name keeps it as written (a symlinked checkout is named by its link).
    let name = root
        .file_name()
        .map(ToOwned::to_owned)
        .or_else(|| root.canonicalize().ok()?.file_name().map(ToOwned::to_owned))?;
    label(&name.to_string_lossy())
}

/// The address of one service of one checkout.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ServiceAddress {
    /// `api.shop--coral.localhost`.
    pub hostname: String,
    /// The port the process listens on, when it has one.
    pub port: Option<u16>,
    /// What a browser or an agent opens: `http://<hostname>[:<proxy port>]` while the proxy runs, else
    /// `http://localhost:<port>`.
    pub url: Option<String>,
}

/// How one checkout names its services: the site label and one unique label per service.
#[derive(Debug, Clone)]
pub struct Scope {
    site: String,
    primary: Option<String>,
    /// The running proxy (`atlas_core::proxy::running`); `None`: URLs point at the port itself.
    proxy: Option<crate::proxy::State>,
    /// Service → (label, set by `host:`).
    labels: BTreeMap<String, (String, bool)>,
}

impl Scope {
    /// `project` is atlas.yaml's `name` (no usable label: `app`), `worktree` comes from [`worktree_label`],
    /// `primary` names the service that gets the bare `<project>.<tld>`, `services` lists every service with its
    /// `host:`.
    ///
    /// Labels Atlas derives never collide: a `host:` is used as written; a name that already is a DNS label (`api`)
    /// is its own label; any other name (`api_v1`, `dev:2`, `项目`) gets its sanitized label, plus a stable hash of
    /// the name when another derived label is the same. A `host:` never moves another service's label, so a `host:`
    /// that takes a hostname already in use stays a clash, which `atlas config check` reports.
    pub fn new<'a>(
        project: &str,
        worktree: Option<&str>,
        primary: Option<&str>,
        services: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    ) -> Self {
        let services: Vec<(&str, Option<String>)> = services
            .into_iter()
            .map(|(name, host)| (name, host.and_then(label)))
            .collect();
        let mut taken: HashMap<String, usize> = HashMap::new();
        for (name, _) in services.iter().filter(|(_, host)| host.is_none()) {
            if let Some(l) = label(name) {
                *taken.entry(l).or_default() += 1;
            }
        }
        let labels = services
            .into_iter()
            .map(|(name, host)| {
                let entry = match host {
                    Some(h) => (h, true),
                    None => match label(name) {
                        Some(l) if l == name || taken[&l] == 1 => (l, false),
                        Some(l) => (with_hash(&l, name), false),
                        None => (with_hash("svc", name), false),
                    },
                };
                (name.to_string(), entry)
            })
            .collect();
        let project = label(project).unwrap_or_else(|| "app".into());
        Scope {
            site: site(&project, worktree),
            primary: primary.map(str::to_string),
            proxy: None,
            labels,
        }
    }

    /// URLs go through `proxy` when there is one: the name instead of the port.
    pub fn via_proxy(mut self, proxy: Option<crate::proxy::State>) -> Self {
        self.proxy = proxy;
        self
    }

    /// The hostname of `service`. The primary is the bare `<site>.<tld>` unless it has a `host:`.
    pub fn hostname(&self, service: &str) -> String {
        let (l, explicit) = self.labels.get(service).cloned().unwrap_or_else(|| {
            (
                label(service).unwrap_or_else(|| with_hash("svc", service)),
                false,
            )
        });
        if !explicit && self.primary.as_deref() == Some(service) {
            return format!("{}.{DEFAULT_TLD}", self.site);
        }
        format!("{l}.{}.{DEFAULT_TLD}", self.site)
    }

    /// `service`'s address.
    pub fn address(&self, service: &str, port: Option<u16>) -> ServiceAddress {
        let hostname = self.hostname(service);
        let url = port.map(|p| match &self.proxy {
            Some(proxy) => proxy.url(&hostname),
            None => format!("http://localhost:{p}"),
        });
        ServiceAddress {
            hostname,
            port,
            url,
        }
    }
}

/// `<project>[--<worktree>]` as one label. [`label`] collapses `-` runs, so neither part contains `--` and the join
/// is unambiguous; an over-long pair replaces the worktree part with its stable hash.
fn site(project: &str, worktree: Option<&str>) -> String {
    let Some(w) = worktree else {
        return project.to_string();
    };
    let full = format!("{project}{WORKTREE_JOIN}{w}");
    if full.len() <= MAX_LABEL {
        return full;
    }
    let hash = format!("{:08x}", fnv1a(w.as_bytes()));
    let room = MAX_LABEL - hash.len() - WORKTREE_JOIN.len();
    let project = project[..project.len().min(room)].trim_end_matches('-');
    format!("{project}{WORKTREE_JOIN}{hash}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_lowercase_dns_labels_with_single_interior_dashes() {
        for (input, want) in [
            ("api", Some("api")),
            ("API_Gateway", Some("api-gateway")),
            ("web--admin", Some("web-admin")),
            ("--edge--", Some("edge")),
            ("café 2", Some("caf-2")),
            ("my.app", Some("my-app")),
            ("___", None),
            ("项目", None),
            ("", None),
        ] {
            assert_eq!(label(input).as_deref(), want, "{input:?}");
        }
    }

    #[test]
    fn a_long_label_is_cut_to_63_bytes_with_a_stable_hash_that_tells_names_apart() {
        let a = label(&"a".repeat(80)).unwrap();
        let b = label(&format!("{}b", "a".repeat(79))).unwrap();
        assert_eq!(a.len(), 63);
        assert_eq!(b.len(), 63);
        assert_ne!(a, b, "two long names sharing a prefix must not collide");
        assert_eq!(a, label(&"a".repeat(80)).unwrap(), "same input, same label");
        assert_eq!(
            label(&"x".repeat(63)).unwrap(),
            "x".repeat(63),
            "63 is not cut"
        );
    }

    const SHOP: [(&str, Option<&str>); 3] = [("web", None), ("api", None), ("docs", Some("guide"))];

    #[test]
    fn hostnames_of_a_main_checkout_a_worktree_the_primary_and_a_host_override() {
        let main = Scope::new("Shop", None, Some("web"), SHOP);
        assert_eq!(main.hostname("web"), "shop.localhost");
        assert_eq!(main.hostname("api"), "api.shop.localhost");
        assert_eq!(main.hostname("docs"), "guide.shop.localhost");
        let www = Scope::new("Shop", None, Some("web"), [("web", Some("www"))]);
        assert_eq!(
            www.hostname("web"),
            "www.shop.localhost",
            "host: beats primary"
        );

        let wt = Scope::new("Shop", Some("coral"), Some("web"), SHOP);
        assert_eq!(wt.hostname("web"), "shop--coral.localhost");
        assert_eq!(wt.hostname("api"), "api.shop--coral.localhost");
    }

    // A worktree named like a service must not take the service's name: with a `<wt>.<svc>.<app>` prefix (portless'
    // default) worktree `api` of service `web` and service `api` of worktree `web` would both read `api.web.shop`.
    #[test]
    fn a_worktree_never_collides_with_a_service_of_another_checkout() {
        let svcs = [("api", None), ("web", None)];
        let all: Vec<String> = [None, Some("api"), Some("web")]
            .into_iter()
            .flat_map(|wt| {
                let s = Scope::new("shop", wt, None, svcs);
                [s.hostname("api"), s.hostname("web")]
            })
            .collect();
        let unique: std::collections::BTreeSet<_> = all.iter().collect();
        assert_eq!(unique.len(), all.len(), "{all:?}");
    }

    // Regression (found by the gate on #870): zero-config detection names services after package.json scripts, and
    // `dev:2` and `dev:#2` both sanitize to `dev-2`. Treated as a config error, it made a detected project unloadable
    // (and would have broken an existing atlas.yaml with `api_v1` and `api-v1`). Derived labels are unique by
    // construction instead; a name that already is a label keeps it.
    #[test]
    fn names_that_sanitize_alike_get_distinct_stable_labels_and_a_clean_name_keeps_its_own() {
        let svcs = [
            ("dev-2", None),
            ("dev:2", None),
            ("dev:#2", None),
            ("项目", None),
            ("服务", None),
        ];
        let s = Scope::new("p", None, None, svcs);
        let hosts: Vec<String> = svcs.iter().map(|(n, _)| s.hostname(n)).collect();
        let unique: std::collections::BTreeSet<_> = hosts.iter().collect();
        assert_eq!(unique.len(), hosts.len(), "{hosts:?}");
        assert_eq!(s.hostname("dev-2"), "dev-2.p.localhost");
        assert!(s.hostname("dev:2").starts_with("dev-2-"), "{hosts:?}");
        for h in &hosts {
            assert!(h.split('.').all(|l| !l.is_empty() && l.len() <= 63), "{h}");
        }
        // Stable: the same config names them the same way, whatever the order the services come in.
        let mut rev = svcs;
        rev.reverse();
        let again = Scope::new("p", None, None, rev);
        assert_eq!(again.hostname("dev:2"), s.hostname("dev:2"));
        // Unique names stay readable: no hash when nothing collides.
        assert_eq!(
            Scope::new("p", None, None, [("api_v1", None)]).hostname("api_v1"),
            "api-v1.p.localhost"
        );
    }

    #[test]
    fn an_over_long_project_and_worktree_pair_stays_one_valid_label_and_distinct() {
        let p = "p".repeat(60);
        let a = Scope::new(&p, Some("feature-one"), None, SHOP).hostname("api");
        let b = Scope::new(&p, Some("feature-two"), None, SHOP).hostname("api");
        assert_ne!(a, b);
        for h in [&a, &b] {
            assert!(h.split('.').all(|l| !l.is_empty() && l.len() <= 63), "{h}");
            assert!(
                h.contains("--"),
                "the worktree join survives shortening: {h}"
            );
        }
    }

    #[test]
    fn a_project_name_with_no_usable_label_falls_back_to_app() {
        assert_eq!(
            Scope::new("项目", None, None, SHOP).hostname("web"),
            "web.app.localhost"
        );
    }

    #[test]
    fn address_url_is_localhost_with_the_port_until_the_proxy_exists() {
        let s = Scope::new("shop", None, None, SHOP);
        let a = s.address("api", Some(3001));
        assert_eq!(a.url.as_deref(), Some("http://localhost:3001"));
        assert_eq!(a.hostname, "api.shop.localhost");
        assert_eq!(s.address("worker", None).url, None);
    }

    #[test]
    fn with_a_running_proxy_the_url_is_the_name_and_a_portless_service_still_has_none() {
        let s = Scope::new("shop", None, None, SHOP).via_proxy(Some(crate::proxy::State {
            pid: 1,
            port: 80,
            ..Default::default()
        }));
        assert_eq!(
            s.address("api", Some(20001)).url.as_deref(),
            Some("http://api.shop.localhost")
        );
        assert_eq!(s.address("worker", None).url, None);
        let high = Scope::new("shop", None, None, SHOP).via_proxy(Some(crate::proxy::State {
            pid: 1,
            port: 7980,
            ..Default::default()
        }));
        assert_eq!(
            high.address("api", Some(20001)).url.as_deref(),
            Some("http://api.shop.localhost:7980")
        );
    }

    #[test]
    fn only_a_linked_worktree_has_a_worktree_label() {
        let tmp = tempfile::tempdir().unwrap();
        let main = tmp.path().join("shop");
        std::fs::create_dir_all(main.join(".git")).unwrap();
        let linked = tmp.path().join("Coral Reef");
        std::fs::create_dir_all(&linked).unwrap();
        std::fs::write(
            linked.join(".git"),
            "gitdir: ../shop/.git/worktrees/coral\n",
        )
        .unwrap();
        let plain = tmp.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();

        assert_eq!(worktree_label(&main), None);
        assert_eq!(worktree_label(&linked).as_deref(), Some("coral-reef"));
        assert_eq!(worktree_label(&plain), None);
    }

    // `atlas dev --detach` starts the runner with `--dir .`, and a path ending in `.` or `..` has no `file_name()`: a
    // linked worktree's runner called itself by the main checkout's name (`shop.localhost`), took the main checkout's
    // route and showed its URL as its own. A root like that names the same directory as its absolute path.
    #[test]
    fn a_root_ending_in_dot_dot_keeps_the_label_of_the_worktree_it_names() {
        let tmp = tempfile::tempdir().unwrap();
        let linked = tmp.path().join("coral");
        std::fs::create_dir_all(linked.join("sub")).unwrap();
        std::fs::write(
            linked.join(".git"),
            "gitdir: ../shop/.git/worktrees/coral\n",
        )
        .unwrap();
        assert_eq!(
            worktree_label(&linked.join("sub/..")).as_deref(),
            Some("coral")
        );
    }
}
