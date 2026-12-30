//! The registry of crew servers, how each is reached, and the commands that edit it.

use super::*;

/// The SSH address the user installed a crew server with (`ubuntu@host`, plus the port when it is not 22, plus the
/// private key FILE they picked for it, when they did).
///
/// This is an address, like a `Host` entry in `~/.ssh/config`: never a password or the contents of a key (the key
/// is a path to a file of this computer; the account and sudo passwords go to the CLI once and are not kept). The
/// crew service user in [`CrewServer::host`] cannot `sudo`, and `atlas crew browsers install|status` need an
/// account that can, so Settings reads it from here instead of asking every time.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AdminAddress {
    pub target: String,
    /// Absent for the default port 22.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The private key file picked with "Choose another key" (`ssh -i`); absent when ssh finds the key by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
}

impl AdminAddress {
    /// The port 22 and "no port" are the same address, and an empty key path is no key: keep one spelling in the file.
    fn normalized(self) -> Self {
        Self {
            port: self.port.filter(|&p| p != 22),
            identity: self.identity.filter(|i| !i.is_empty()),
            ..self
        }
    }
}

/// How this desktop reaches a crew server.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    /// The owner's install and admin path: `ssh` to the crew user, a tunnel to its hostd.
    #[default]
    Ssh,
    /// A paired device of the server (`atlas_host::mobile::dial`): no ssh, no shell, scopes decide every command.
    Iroh,
}

impl Transport {
    fn is_ssh(&self) -> bool {
        *self == Self::Ssh
    }
}

/// An entry in the crew-servers registry.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CrewServer {
    /// SSH target, e.g. `atlas-crew@server` (a server installed as "Atlas Bot" is `atlas-bot@server`).
    pub host: String,
    /// Human-readable label shown in the sidebar.
    pub name: String,
    /// The ssh port of the server; absent for the default 22 and for servers added before the field existed
    /// (a port from `~/.ssh/config` still applies to those).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The picked private key file the server is reached with (every ssh call of the desktop and of the relay);
    /// absent when ssh finds the key by itself. Follows the admin address, like the port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identity: Option<String>,
    /// The admin address the server was installed with. Absent for servers added before this field existed
    /// (and for servers added by hand, until the user types one in Settings).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminAddress>,
    /// `ssh` (absent in the file: every server added before this field) or `iroh`. An iroh entry's `host` is the
    /// server's node id, and the desktop reaches it with this computer's own key (`crew_iroh.rs`).
    #[serde(default, skip_serializing_if = "Transport::is_ssh")]
    pub transport: Transport,
    /// The server's hostd node id, learned when a phone invite was made for an ssh entry. It is how one server that
    /// is reached both ways stays one entry (`iroh` below).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Where an iroh connection finds the server: its node id, the addresses and the relay of the pairing link.
    /// Present on an iroh entry; on an ssh entry only when this computer also joined it that way (the owner's
    /// second path: ssh stays the one that is used).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iroh: Option<atlas_host::mobile::dial::Target>,
}

impl CrewServer {
    /// The key the webview and the host hub know it by: `ssh:<host>` or `iroh:<node id>`.
    pub fn key(&self) -> String {
        host_key(self.transport, &self.host)
    }

    /// The server's node id, when known.
    pub fn node_id(&self) -> Option<&str> {
        self.iroh
            .as_ref()
            .map(|t| t.node.as_str())
            .or(self.node.as_deref())
    }
}

/// `ssh:<host>` or `iroh:<node id>`: the routing key of a crew server in the host hub and the webview.
pub fn host_key(transport: Transport, host: &str) -> String {
    match transport {
        Transport::Ssh => format!("ssh:{host}"),
        Transport::Iroh => format!("iroh:{host}"),
    }
}

/// `Some(reason)` when `host_key` is a server this computer reaches over iroh: what needs ssh (install, update,
/// browsers, an engine's sign-in terminal) is the owner's, and the reason names that.
pub fn ssh_only(host_key: &str) -> Result<(), String> {
    ssh_only_in(&load(), host_key)
}

fn ssh_only_in(hosts: &[CrewServer], host_key: &str) -> Result<(), String> {
    let Some(node) = host_key.strip_prefix("iroh:") else {
        return Ok(());
    };
    let name = hosts
        .iter()
        .find(|h| h.transport == Transport::Iroh && h.host == node)
        .map_or(node, |h| h.name.as_str());
    Err(t!("native_crew_owner_only", server = name))
}

pub(crate) fn path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_default()
        .join(".atlas/desktop/crew-servers.json")
}

pub fn load() -> Vec<CrewServer> {
    load_from(&path())
}

/// [`load`] of the registry at `file`.
pub(crate) fn load_at(file: &std::path::Path) -> Vec<CrewServer> {
    load_from(file)
}

/// The registry after joining the server `target` names over iroh, as `name`. A server already in it (by node id,
/// over ssh or iroh) is returned as it is.
pub(crate) fn with_iroh(
    hosts: &mut Vec<CrewServer>,
    target: atlas_host::mobile::dial::Target,
    name: String,
) -> CrewServer {
    if let Some(e) = hosts
        .iter()
        .find(|h| h.node_id() == Some(target.node.as_str()))
    {
        return e.clone();
    }
    let entry = CrewServer {
        host: target.node.clone(),
        name,
        port: None,
        identity: None,
        admin: None,
        transport: Transport::Iroh,
        node: None,
        iroh: Some(target),
    };
    hosts.push(entry.clone());
    entry
}

/// The registered servers. A file that cannot be parsed is set aside (`crew-servers.json.corrupt-<unix_ms>`, logged)
/// and reads as no servers: the next "add a server" used to overwrite it, taking the only copy of every server's
/// name, port and key path with it.
fn load_from(p: &std::path::Path) -> Vec<CrewServer> {
    use atlas_host::paths::{Loaded, read_json_or_aside};
    match read_json_or_aside(p) {
        Ok(Loaded::Ok(hosts)) => hosts,
        Ok(Loaded::Missing | Loaded::Corrupt(_)) => vec![],
        Err(e) => {
            // i18n-ignore: log
            eprintln!("atlas: cannot read {}: {e}", p.display());
            vec![]
        }
    }
}

fn save(hosts: &[CrewServer]) -> Result<(), String> {
    save_to(&path(), hosts)
}

/// Atomic (temp file, flush, rename): a crash or a full disk mid-save leaves the previous registry, not half of one.
fn save_to(p: &std::path::Path, hosts: &[CrewServer]) -> Result<(), String> {
    let data = serde_json::to_string_pretty(hosts).map_err(|e| e.to_string())?;
    crate::registry::write_atomic(p, &data)
}

/// The registry after registering `host`. An entry that exists keeps its name; a given `admin` replaces its admin
/// address (a re-install with another account) and `None` leaves what is there. `true` when the host is new.
fn with_server(
    hosts: &mut Vec<CrewServer>,
    host: &str,
    name: String,
    admin: Option<AdminAddress>,
) -> (CrewServer, bool) {
    let admin = admin.map(AdminAddress::normalized);
    // The crew user is reached over the sshd the install ran against: that port is the server's.
    let port = admin.as_ref().and_then(|a| a.port);
    let identity = admin.as_ref().and_then(|a| a.identity.clone());
    if let Some(e) = hosts.iter_mut().find(|h| h.host == host) {
        if admin.is_some() {
            e.admin = admin;
            e.port = port;
            e.identity = identity;
        }
        return (e.clone(), false);
    }
    let entry = CrewServer {
        host: host.to_string(),
        name,
        port,
        identity,
        admin,
        transport: Transport::Ssh,
        node: None,
        iroh: None,
    };
    hosts.push(entry.clone());
    (entry, true)
}

/// How to ssh to the crew server `host` (a registry host, or an `ssh:`-prefixed hostd key): its
/// registered port and picked key, or the defaults. The one place the desktop turns a server into an ssh address.
pub fn server_ssh(host: &str) -> atlas_core::ssh::SshTarget {
    server_ssh_in(&load(), host)
}

pub(super) fn server_ssh_in(hosts: &[CrewServer], host: &str) -> atlas_core::ssh::SshTarget {
    let host = host.strip_prefix("ssh:").unwrap_or(host);
    let entry = hosts.iter().find(|h| h.host == host);
    atlas_core::ssh::SshTarget::new(host, entry.and_then(|h| h.port))
        .with_identity(entry.and_then(|h| h.identity.clone()))
}

/// Where a crewmate (and later an agent started by hand) can live: this computer, the person's other computers, the
/// crew servers (`atlas_host::crew::place`).
#[tauri::command]
pub async fn crew_places(
    hub: tauri::State<'_, std::sync::Arc<crate::host::HostHub>>,
) -> Result<Vec<atlas_host::crew::place::Place>, String> {
    // A hostd that keeps no list of other computers refuses the command: there are none to show.
    let computers = hub
        .call("computer_list", serde_json::json!({}))
        .await
        .unwrap_or_default();
    Ok(atlas_host::crew::place::places(
        &atlas_core::paths::atlas_home(),
        &computers,
    ))
}

/// List all registered crew servers.
#[tauri::command]
pub fn crew_servers_list() -> Vec<CrewServer> {
    load()
}

/// Register a crew server and connect to it immediately.
///
/// The `host` is an SSH target (`user@hostname` or a `~/.ssh/config` alias). It is added
/// to `settings.sshHosts` so `remote::keep` reconnects it on every startup. When the
/// host is already registered, its name is kept; `admin` (the address the install ran
/// against) is stored when given.
#[tauri::command]
pub fn crew_servers_add(
    app: AppHandle,
    host: String,
    name: String,
    admin: Option<AdminAddress>,
) -> Result<CrewServer, String> {
    let _one = REGISTRY_LOCK.lock();
    let mut hosts = load();
    let (entry, is_new) = with_server(&mut hosts, &host, name, admin);
    if is_new {
        // Persist in sshHosts so remote::keep reconnects on startup.
        crate::remote::ssh_add(app, host)?;
    }
    save(&hosts)?;
    Ok(entry)
}

/// Store (or with `None` forget) the admin address of a registered crew server. Same file and write path as the
/// registry itself.
#[tauri::command]
pub fn crew_servers_set_admin(host: String, admin: Option<AdminAddress>) -> Result<(), String> {
    let _one = REGISTRY_LOCK.lock();
    let mut hosts = load();
    set_admin(&mut hosts, &host, admin)?;
    save(&hosts)
}

pub(super) fn set_admin(
    hosts: &mut [CrewServer],
    host: &str,
    admin: Option<AdminAddress>,
) -> Result<(), String> {
    let e = hosts
        .iter_mut()
        .find(|h| h.host == host)
        .ok_or_else(|| t!("native_crew_not_registered", host = host))?;
    e.admin = admin.map(AdminAddress::normalized);
    e.port = e.admin.as_ref().and_then(|a| a.port);
    e.identity = e.admin.as_ref().and_then(|a| a.identity.clone());
    Ok(())
}

/// Serializes every read-modify-write of the registry: the webview's commands and the iroh keepers (a removal by the
/// server) both write it.
static REGISTRY_LOCK: parking_lot::Mutex<()> = parking_lot::Mutex::new(());

/// Change the registry at `file` under the lock, saving only when `f` succeeds.
pub(crate) fn edit_at<R>(
    file: &std::path::Path,
    f: impl FnOnce(&mut Vec<CrewServer>) -> Result<R, String>,
) -> Result<R, String> {
    let _one = REGISTRY_LOCK.lock();
    let mut hosts = load_from(file);
    let r = f(&mut hosts)?;
    save_to(file, &hosts)?;
    Ok(r)
}

/// Remove a crew server from the registry and disconnect it. `host` is the registry host: an ssh target, or the node
/// id of an iroh server.
#[tauri::command]
pub fn crew_servers_remove(app: AppHandle, host: String) -> Result<(), String> {
    let gone = edit_at(&path(), |hosts| {
        let gone = hosts.iter().find(|h| h.host == host).cloned();
        hosts.retain(|h| h.host != host);
        Ok(gone)
    })?;
    match gone {
        Some(e) if e.transport == Transport::Iroh => {
            crate::crew_iroh::forget(&app, &e.host);
            Ok(())
        }
        _ => crate::remote::ssh_remove(app, host),
    }
}

/// Record the node id of the ssh server `host` (`mobile_pair_start` says it). When this computer also joined that
/// server over iroh, the two entries are one server: the ssh entry keeps the iroh link and the iroh entry goes.
/// Returns the key of the entry that went, for the webview to drop.
#[tauri::command]
pub fn crew_servers_set_node(
    app: AppHandle,
    host: String,
    node: String,
) -> Result<Option<String>, String> {
    let dropped = edit_at(&path(), |hosts| merge_node(hosts, &host, &node))?;
    if let Some(d) = &dropped {
        crate::crew_iroh::forget(&app, d.host.as_str());
    }
    Ok(dropped.map(|d| d.key()))
}

fn merge_node(
    hosts: &mut Vec<CrewServer>,
    host: &str,
    node: &str,
) -> Result<Option<CrewServer>, String> {
    if !hosts
        .iter()
        .any(|h| h.host == host && h.transport == Transport::Ssh)
    {
        return Err(t!("native_crew_not_registered", host = host));
    }
    let twin = hosts
        .iter()
        .position(|h| h.transport == Transport::Iroh && h.node_id() == Some(node));
    let dropped = twin.map(|i| hosts.remove(i));
    if let Some(e) = hosts
        .iter_mut()
        .find(|h| h.host == host && h.transport == Transport::Ssh)
    {
        e.node = Some(node.to_string());
        if let Some(d) = &dropped {
            e.iroh = d.iroh.clone();
        }
    }
    Ok(dropped)
}

// ─── SSH key helpers ─────────────────────────────────────────────────────────

/// The servers in the user's `~/.ssh/config`, each resolved by `ssh -G` (effective user, host name, port, key), for
/// the picker of "Add a crew server". Never an error: no file, an unreadable one or no `ssh` is an empty list and the
/// free-text field stays. Runs off the main thread: it spawns up to eight `ssh -G` at a time, each bounded to 5 s.
#[tauri::command]
pub async fn ssh_hosts_list() -> Vec<atlas_core::ssh_config::SshHost> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    tokio::task::spawn_blocking(move || atlas_core::ssh_config::list_hosts(&home))
        .await
        .unwrap_or_default()
}

#[cfg(test)]
mod iroh_tests {
    use super::*;
    use atlas_host::mobile::dial::Target;

    const NODE: &str = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809";

    fn target() -> Target {
        Target {
            node: NODE.into(),
            addrs: vec!["192.168.68.50:4433".into()],
            relay: Some("https://relay.example/".into()),
        }
    }

    // An ssh server's entry is what it was: the new fields are absent from the file (an older Atlas reads it back).
    // An iroh entry carries its transport and where to find the server, and nothing else.
    #[test]
    fn an_ssh_entry_is_unchanged_in_the_file_and_an_iroh_entry_says_how_to_find_the_server() {
        let mut hosts = vec![];
        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), None);
        with_iroh(&mut hosts, target(), "Ship".into());
        let v = serde_json::to_value(&hosts).unwrap();
        assert_eq!(
            v[0],
            serde_json::json!({"host": "atlas-crew@srv", "name": "srv"})
        );
        assert_eq!(
            v[1],
            serde_json::json!({
                "host": NODE, "name": "Ship", "transport": "iroh",
                "iroh": {"node": NODE, "addrs": ["192.168.68.50:4433"], "relay": "https://relay.example/"},
            })
        );
        let back: Vec<CrewServer> = serde_json::from_value(v).unwrap();
        assert_eq!(back, hosts);
        assert_eq!(back[0].key(), "ssh:atlas-crew@srv");
        assert_eq!(back[1].key(), format!("iroh:{NODE}"));
    }

    // The same server reached both ways is one entry: joining a server that is here (by node id, whichever way) adds
    // nothing; learning the node id of an ssh entry that has an iroh twin folds the twin into it.
    #[test]
    fn one_server_reached_both_ways_is_one_entry() {
        let mut hosts = vec![];
        with_iroh(&mut hosts, target(), "Ship".into());
        let again = with_iroh(&mut hosts, target(), "other name".into());
        assert_eq!((hosts.len(), again.name.as_str()), (1, "Ship"));

        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), None);
        let dropped = merge_node(&mut hosts, "atlas-crew@srv", NODE)
            .unwrap()
            .unwrap();
        assert_eq!(dropped.key(), format!("iroh:{NODE}"));
        assert_eq!(hosts.len(), 1);
        assert_eq!(
            hosts[0].transport,
            Transport::Ssh,
            "ssh stays the one that is used"
        );
        assert_eq!(hosts[0].node_id(), Some(NODE));
        assert_eq!(
            hosts[0].iroh.as_ref().unwrap().relay.as_deref(),
            Some("https://relay.example/")
        );
        // The node id of a server with no twin is only recorded; an unknown server is an error.
        with_server(&mut hosts, "atlas-crew@other", "o".into(), None);
        assert!(
            merge_node(&mut hosts, "atlas-crew@other", "ff")
                .unwrap()
                .is_none()
        );
        assert!(merge_node(&mut hosts, "atlas-crew@nope", "ff").is_err());
    }

    // Install, update, browsers and the engine sign-in run over ssh: on a joined server they are the owner's, and the
    // refusal names the server, never an ssh error.
    #[test]
    fn ssh_only_actions_are_refused_on_a_joined_server_naming_it_and_the_owner() {
        let mut hosts = vec![];
        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), None);
        with_iroh(&mut hosts, target(), "Ship".into());
        assert!(ssh_only_in(&hosts, "ssh:atlas-crew@srv").is_ok());
        let why = ssh_only_in(&hosts, &format!("iroh:{NODE}")).unwrap_err();
        assert!(why.contains("Ship") && why.contains("owner"), "{why}");
        assert!(!why.to_lowercase().contains("ssh: "), "{why}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn admin(target: &str, port: Option<u16>) -> Option<AdminAddress> {
        Some(AdminAddress {
            target: target.into(),
            port,
            identity: None,
        })
    }

    /// `crew-servers.json` exactly as the desktop wrote it before `admin` existed: the old two-field struct,
    /// serialized the way `save` always did. `UPDATE_FIXTURES=1` rewrites it.
    fn pre_admin_registry() -> std::path::PathBuf {
        #[derive(Serialize)]
        struct Before {
            host: String,
            name: String,
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("src/fixtures/crew-servers-before-admin.json");
        if std::env::var_os("UPDATE_FIXTURES").is_some() {
            let old = [
                Before {
                    host: "atlas-crew@10.0.0.5".into(),
                    name: "Ship".into(),
                },
                Before {
                    host: "atlas-bot@legacy.example.com".into(),
                    name: "Old Atlas Bot server".into(),
                },
            ];
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, serde_json::to_string_pretty(&old).unwrap()).unwrap();
        }
        path
    }

    // Servers added before `admin` existed keep loading, keep their names, and have no admin address (Settings
    // asks once). Nothing is rewritten by loading.
    #[test]
    fn a_registry_from_before_admin_loads_and_has_no_admin() {
        let hosts = load_from(&pre_admin_registry());
        assert_eq!(
            hosts.len(),
            2,
            "the old file must load, not fall back to empty"
        );
        assert_eq!(hosts[0].host, "atlas-crew@10.0.0.5");
        assert_eq!(hosts[1].name, "Old Atlas Bot server");
        assert!(hosts.iter().all(|h| h.admin.is_none()));
    }

    // The install records the address the user typed, on the real registry serializer: `admin` is
    // `{target, port?}`, port 22 is spelled as none, and the file holds nothing else about the install.
    #[test]
    fn adding_a_server_records_the_admin_address_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let mut hosts = load_from(&file);
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", Some(2222)),
        );
        with_server(
            &mut hosts,
            "atlas-crew@b",
            "b".into(),
            admin("ubuntu@b", Some(22)),
        );
        with_server(&mut hosts, "atlas-crew@c", "c".into(), None);
        save_to(&file, &hosts).unwrap();

        let written: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(
            written,
            serde_json::json!([
                {"host": "atlas-crew@srv", "name": "srv", "port": 2222, "admin": {"target": "ubuntu@srv", "port": 2222}},
                {"host": "atlas-crew@b", "name": "b", "admin": {"target": "ubuntu@b"}},
                {"host": "atlas-crew@c", "name": "c"},
            ])
        );
        assert_eq!(load_from(&file), hosts, "what was written loads back");
    }

    // A re-install against another account replaces the address; adding again without one leaves it.
    #[test]
    fn registering_a_known_server_updates_admin_only_when_given() {
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", None),
        );
        let (e, is_new) = with_server(&mut hosts, "atlas-crew@srv", "other".into(), None);
        assert!(!is_new);
        assert_eq!(e.admin, admin("ubuntu@srv", None));
        assert_eq!(e.name, "srv", "an existing entry keeps its name");
        let (e, _) = with_server(
            &mut hosts,
            "atlas-crew@srv",
            "x".into(),
            admin("root@srv", Some(2200)),
        );
        assert_eq!(e.admin, admin("root@srv", Some(2200)));
        assert_eq!(hosts.len(), 1);
    }

    // Editing the address in Settings persists through the same file; clearing it removes the key; an unknown
    // server is an error, never a silent no-op.
    #[test]
    fn set_admin_edits_one_entry_and_refuses_an_unknown_one() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let mut hosts = load_from(&pre_admin_registry());
        set_admin(
            &mut hosts,
            "atlas-crew@10.0.0.5",
            admin("ubuntu@10.0.0.5", Some(2222)),
        )
        .unwrap();
        save_to(&file, &hosts).unwrap();
        let back = load_from(&file);
        assert_eq!(back[0].admin, admin("ubuntu@10.0.0.5", Some(2222)));
        assert_eq!(back[1].admin, None, "the other server is untouched");

        let mut hosts = back;
        set_admin(&mut hosts, "atlas-crew@10.0.0.5", None).unwrap();
        save_to(&file, &hosts).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains("admin"));
        assert!(set_admin(&mut hosts, "atlas-crew@nope", None).is_err());
    }

    // The file holds an address, never a credential: whatever the install was given besides the address (the sudo
    // password goes to the CLI's stdin) cannot reach it, and `AdminAddress` has no field that could carry one.
    #[test]
    fn the_registry_file_never_holds_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let secret = "s3cret-sudo-password";
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", Some(2222)),
        );
        // The install command takes the password as an argument of its own; the registry call never sees it.
        let argv = install_argv("ubuntu@srv", Some(2222), true, true, None);
        assert!(argv.iter().all(|a| !a.contains(secret)));
        save_to(&file, &hosts).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains(secret));
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        // A set: serde_json orders keys by insertion only with its `preserve_order` feature, which feature
        // unification turns on in some builds and not others (CI on Linux and Windows read the other order).
        let mut keys: Vec<&String> = v[0]["admin"].as_object().unwrap().keys().collect();
        keys.sort();
        assert_eq!(
            keys,
            ["port", "target"],
            "an address has a target and a port, nothing else"
        );
    }

    fn roundtrip(hosts: &[CrewServer]) {
        let tmp = tempfile::NamedTempFile::new().unwrap();
        let data = serde_json::to_string_pretty(hosts).unwrap();
        std::fs::write(tmp.path(), data).unwrap();
        let back: Vec<CrewServer> =
            serde_json::from_str(&std::fs::read_to_string(tmp.path()).unwrap()).unwrap();
        assert_eq!(hosts, back.as_slice());
    }

    #[test]
    fn empty_list_roundtrips() {
        roundtrip(&[]);
    }

    #[test]
    fn entries_roundtrip() {
        roundtrip(&[
            CrewServer {
                host: "atlas-bot@server".into(),
                name: "My Server".into(),
                port: None,
                identity: None,
                admin: None,
                ..Default::default()
            },
            CrewServer {
                host: "atlas-bot@192.168.1.5".into(),
                name: "Local VM".into(),
                port: Some(2222),
                identity: Some("/home/me/.ssh/id_work".into()),
                admin: Some(AdminAddress {
                    target: "ubuntu@192.168.1.5".into(),
                    port: Some(2222),
                    identity: Some("/home/me/.ssh/id_work".into()),
                }),
                ..Default::default()
            },
        ]);
    }

    // Issue #355: the registry kept no port, so check, install, sign-in and the relay all dialled 22. A server
    // registered with an admin address on 2222 is reached on 2222 by every ssh call, and 22 is no port.
    #[test]
    fn a_registered_port_reaches_the_ssh_address_of_every_call() {
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", Some(2222)),
        );
        with_server(
            &mut hosts,
            "atlas-crew@plain",
            "plain".into(),
            admin("ubuntu@plain", Some(22)),
        );
        with_server(&mut hosts, "atlas-crew@hand", "hand".into(), None);
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@srv").port, Some(2222));
        assert_eq!(
            server_ssh_in(&hosts, "ssh:atlas-crew@srv").port,
            Some(2222),
            "a hostd key is a registry host with a prefix"
        );
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@plain").port, None);
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@hand").port, None);
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@unknown").port, None);
        // Re-installing against the default port clears a stale one.
        with_server(
            &mut hosts,
            "atlas-crew@srv",
            "srv".into(),
            admin("ubuntu@srv", None),
        );
        assert_eq!(server_ssh_in(&hosts, "atlas-crew@srv").port, None);
    }

    // A registry written before `port` existed keeps loading (the pre-admin fixture has neither field), and a
    // file with a port reads back the same value, written only when it is not the default.
    #[test]
    fn the_port_is_optional_in_the_file_and_never_written_for_22() {
        let old: Vec<CrewServer> = serde_json::from_str(
            r#"[{"host":"atlas-crew@a","name":"A","admin":{"target":"u@a","port":2222}}]"#,
        )
        .unwrap();
        assert_eq!(
            old[0].port, None,
            "an old entry has no port until it is re-registered"
        );
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        let mut hosts = vec![];
        with_server(
            &mut hosts,
            "atlas-crew@b",
            "b".into(),
            admin("u@b", Some(2200)),
        );
        with_server(
            &mut hosts,
            "atlas-crew@c",
            "c".into(),
            admin("u@c", Some(22)),
        );
        save_to(&file, &hosts).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v[0]["port"], 2200);
        assert!(v[1].get("port").is_none(), "{v}");
        assert_eq!(load_from(&file), hosts);
    }

    // #517: the key picked in "Add a crew server" is passed to the CLI by PATH, for the install and for the
    // browsers commands, and an empty path means "no key picked".
    #[test]
    fn a_picked_key_reaches_the_cli_by_path_and_an_empty_one_is_no_key() {
        let k = Some(r"C:\Users\me\.ssh\id work");
        let i = install_argv("ubuntu@srv", None, true, false, k);
        let p = i.iter().position(|a| a == "--identity").unwrap();
        assert_eq!(i[p + 1], r"C:\Users\me\.ssh\id work");
        let b = browsers_argv("status", "ubuntu@srv", Some(2222), false, k);
        assert!(
            b.windows(2)
                .any(|w| w[0] == "--identity" && w[1] == r"C:\Users\me\.ssh\id work")
        );
        for none in [None, Some("")] {
            assert!(
                !install_argv("ubuntu@srv", None, false, false, none)
                    .contains(&"--identity".to_string())
            );
            assert!(
                !browsers_argv("install", "ubuntu@srv", None, false, none)
                    .contains(&"--identity".to_string())
            );
        }
    }

    // #517: a server installed with a picked key keeps it: the registry holds it next to the port, and every ssh
    // address built from the registry (the tunnel, check, install of an engine, sign-in) carries `-i`; the
    // reconnect after a restart would otherwise offer the wrong key and fail. A server without one is unchanged.
    #[test]
    fn a_picked_key_is_kept_with_the_server_and_reaches_every_ssh_call() {
        let key = "/home/me/.ssh/id_work";
        let mut hosts = vec![];
        let picked = Some(AdminAddress {
            target: "ubuntu@srv".into(),
            port: Some(2222),
            identity: Some(key.into()),
        });
        with_server(&mut hosts, "atlas-crew@srv", "srv".into(), picked);
        with_server(
            &mut hosts,
            "atlas-crew@other",
            "other".into(),
            admin("ubuntu@other", None),
        );

        let t = server_ssh_in(&hosts, "ssh:atlas-crew@srv");
        assert_eq!(t.identity.as_deref(), Some(std::path::Path::new(key)));
        for a in [
            t.terminal_argv("codex"),
            t.exec_argv("true"),
            t.tunnel_argv("/a:/b"),
        ] {
            assert!(a.windows(2).any(|w| w[0] == "-i" && w[1] == key), "{a:?}");
        }
        assert_eq!(server_ssh_in(&hosts, "ssh:atlas-crew@other").identity, None);

        // The file: the key is there for the first server, absent for the second, and reads back the same.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("crew-servers.json");
        save_to(&file, &hosts).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v[0]["identity"], key);
        assert_eq!(v[0]["admin"]["identity"], key);
        assert!(v[1].get("identity").is_none() && v[1]["admin"].get("identity").is_none());
        assert_eq!(load_from(&file), hosts);

        // Editing the admin address in Settings keeps or drops the key with it, and an empty path is no key.
        set_admin(&mut hosts, "atlas-crew@srv", admin("ubuntu@srv", None)).unwrap();
        assert_eq!(hosts[0].identity, None);
        let blank = Some(AdminAddress {
            target: "ubuntu@srv".into(),
            port: None,
            identity: Some(String::new()),
        });
        set_admin(&mut hosts, "atlas-crew@srv", blank).unwrap();
        assert_eq!(hosts[0].identity, None);
    }

    // Same class as the workspace that bricked the app: a registry that does not parse must not be overwritten by
    // the next save (the old `std::fs::write` was also not atomic, which is how a file gets half-written).
    #[test]
    fn an_unreadable_registry_is_set_aside_and_a_later_save_does_not_lose_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("desktop/crew-servers.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let broken = br#"[{"host":"atlas-crew@srv","name":"Sr"#;
        std::fs::write(&file, broken).unwrap();
        let mut hosts = load_from(&file);
        assert!(hosts.is_empty());
        let aside: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().contains("crew-servers.json.corrupt-"))
            .collect();
        assert_eq!(aside.len(), 1, "the bytes are kept beside the original");
        assert_eq!(std::fs::read(&aside[0]).unwrap(), broken);
        with_server(&mut hosts, "atlas-crew@new", "New".into(), None);
        save_to(&file, &hosts).unwrap();
        assert_eq!(load_from(&file), hosts);
        assert_eq!(
            std::fs::read(&aside[0]).unwrap(),
            broken,
            "a save never touches the kept copy"
        );
    }

    #[test]
    fn saving_the_registry_leaves_no_temp_file_and_creates_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("fresh/desktop/crew-servers.json");
        let mut hosts = vec![];
        with_server(&mut hosts, "atlas-crew@srv", "Srv".into(), None);
        save_to(&file, &hosts).unwrap();
        let names: Vec<_> = std::fs::read_dir(file.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["crew-servers.json"]);
    }
}
