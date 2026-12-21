//! `crew_agui_engine_get` and `crew_agui_engine_set` (R9, #706): where a crewmate's remote AG-UI agent is and how its
//! last run went. The address, the credential's name and the bounds live in `crew/<id>/agui-engine.json`
//! (`crew::agui::config`), never in `crewmate.json`; the credential itself is a crewmate secret and never travels here.

use serde_json::{Value, json};

use crate::crew::agui::config::{self, Auth, Tools};
use crate::server::Hub;

/// The arguments of `crew_agui_engine_set`.
pub(crate) struct EngineSet {
    pub id: String,
    pub url: String,
    /// `None`: leave it; `Some(null)`: take it off; `Some({header, scheme?, secret})`: set it.
    pub auth: Option<Value>,
    pub tools: Option<String>,
    pub max_history_bytes: Option<usize>,
    pub state_bytes: Option<usize>,
    pub idle_secs: Option<u64>,
}

fn crewmate_with_agui(hub: &Hub, id: &str) -> Result<crate::crew::Crewmate, String> {
    let c = hub
        .crew
        .store
        .load_crewmate(id)
        .map_err(|_| format!("crewmate {id} not found"))?;
    match &c.engine {
        Some(e) if e.kind == crate::crew::agui::engine::KIND => Ok(c),
        _ => Err(format!("crewmate {id} does not use the agui engine")),
    }
}

/// `CrewAguiEngineGet`
pub(crate) fn engine_get(hub: &Hub, id: &str) -> Result<Value, String> {
    crewmate_with_agui(hub, id)?;
    let dir = hub.crew.store.crewmate_dir(id);
    let status = config::load_status(&dir);
    Ok(match config::load_config(&dir) {
        Ok(c) => json!({
            "configured": true,
            "url": c.url,
            "host": c.host(),
            "auth": c.auth.as_ref().map(|a| json!({"header": a.header, "scheme": a.scheme, "secret": a.secret})),
            "tools": c.tools,
            "max_history_bytes": c.max_history_bytes,
            "state_bytes": c.state_bytes,
            "idle_secs": c.idle_secs,
            "status": status,
        }),
        Err(e) => json!({"configured": false, "error": e, "status": status}),
    })
}

/// The settings `a` asks for, on top of `before` (the crewmate's current file, if it has one), checked: the one place
/// `crew_agui_engine_set` and `crewmate_create {agui}` build them.
fn config_from(
    before: Option<config::Config>,
    a: &EngineSet,
    own_ports: &[u16],
) -> Result<config::Config, String> {
    let mut c = before.unwrap_or_else(|| config::Config::new(a.url.clone()));
    c.url = a.url.clone();
    match &a.auth {
        None => {}
        Some(Value::Null) => c.auth = None,
        Some(v) => {
            let auth: Auth = serde_json::from_value(v.clone())
                .map_err(|e| format!("auth must be {{header, scheme?, secret}}: {e}"))?;
            c.auth = Some(auth);
        }
    }
    if let Some(t) = &a.tools {
        c.tools = match t.as_str() {
            "atlas" => Tools::Atlas,
            "none" => Tools::None,
            _ => return Err("tools must be atlas or none".into()),
        };
    }
    if let Some(n) = a.max_history_bytes {
        c.max_history_bytes = n;
    }
    if let Some(n) = a.state_bytes {
        c.state_bytes = n;
    }
    if let Some(n) = a.idle_secs {
        c.idle_secs = n;
    }
    c.validate(own_ports)?;
    Ok(c)
}

/// What `crewmate_create {agui: {url, auth?, tools?}}` asks for: the same settings as `crew_agui_engine_set`, checked
/// before anything is made, so an address that would be refused makes no crewmate.
pub(crate) fn spec_check(hub: &Hub, spec: &Value) -> Result<EngineSet, String> {
    let o = spec
        .as_object()
        .ok_or("agui must be {url, auth?, tools?}")?;
    for k in o.keys() {
        if !matches!(k.as_str(), "url" | "auth" | "tools") {
            return Err(format!("agui has no field {k}: url, auth, tools"));
        }
    }
    let a = EngineSet {
        id: String::new(),
        url: o
            .get("url")
            .and_then(Value::as_str)
            .ok_or("agui needs a url")?
            .to_string(),
        auth: o.get("auth").cloned(),
        tools: o.get("tools").and_then(Value::as_str).map(str::to_string),
        max_history_bytes: None,
        state_bytes: None,
        idle_secs: None,
    };
    config_from(None, &a, &own_ports(hub))?;
    Ok(a)
}

/// Writes the settings `spec_check` accepted into the new crewmate's file and audits it, as `crew_agui_engine_set`.
pub(crate) fn spec_apply(hub: &Hub, id: &str, a: EngineSet, origin: &str) -> Result<(), String> {
    let c = config_from(None, &a, &own_ports(hub))?;
    let dir = hub.crew.store.crewmate_dir(id);
    config::save_config(&dir, &c).map_err(|e| format!("{}: {e}", config::ENGINE_FILE))?;
    hub.crew.audit.record(
        Some(id),
        "agui_engine_set",
        json!({
            "host": c.host(),
            "from": Value::Null,
            "auth_secret": c.auth.as_ref().map(|x| x.secret.clone()),
            "tools": c.tools,
            "device": origin,
        }),
    );
    Ok(())
}

/// hostd's own loopback ports an agent address must not be: its hook port, and the AG-UI listener's (the one it is
/// bound to, or the one it is set to).
fn own_ports(hub: &Hub) -> Vec<u16> {
    let a = &hub.crew.agui;
    let bound = a
        .status()
        .addr
        .and_then(|x| x.rsplit(':').next().and_then(|p| p.parse().ok()));
    vec![*hub.agents.port.lock(), bound.unwrap_or(a.config().port)]
}

/// `CrewAguiEngineSet`
pub(crate) fn engine_set(hub: &Hub, a: EngineSet, origin: &str) -> Result<Value, String> {
    crewmate_with_agui(hub, &a.id)?;
    let dir = hub.crew.store.crewmate_dir(&a.id);
    let before = config::load_config(&dir).ok();
    let c = config_from(before.clone(), &a, &own_ports(hub))?;
    config::save_config(&dir, &c).map_err(|e| format!("{}: {e}", config::ENGINE_FILE))?;
    hub.crew.audit.record(
        Some(&a.id),
        "agui_engine_set",
        json!({
            "host": c.host(),
            "from": before.map(|b| b.host()),
            "auth_secret": c.auth.as_ref().map(|x| x.secret.clone()),
            "tools": c.tools,
            "device": origin,
        }),
    );
    engine_get(hub, &a.id)
}

// ── the outbound endpoint (R10, #707) ────────────────────────────────────────

use crate::crew::agui::serve::ListenerConfig;
use crate::crew::agui::tokens::{Grant, Scope};

/// `CrewAguiGet`
pub(crate) fn get(hub: &Hub) -> Value {
    let a = &hub.crew.agui;
    let c = a.config();
    let s = a.status();
    json!({
        "listener": {
            "enabled": c.enabled, "bind": c.bind, "port": c.port, "cors_origins": c.cors_origins,
            "allow_remote": c.allow_remote,
            "running": s.running, "addr": s.addr, "error": s.error,
        },
        "tokens": a.tokens.public(),
    })
}

/// `CrewAguiSet`
pub(crate) fn set(
    hub: &Hub,
    enabled: Option<bool>,
    bind: Option<String>,
    port: Option<u16>,
    cors_origins: Option<Vec<String>>,
    allow_remote: Option<bool>,
    origin: &str,
) -> Result<Value, String> {
    let mut c: ListenerConfig = hub.crew.agui.config();
    if let Some(v) = allow_remote {
        c.allow_remote = v;
    }
    if let Some(v) = enabled {
        c.enabled = v;
    }
    if let Some(v) = bind {
        c.bind = v;
    }
    if let Some(v) = port {
        c.port = v;
    }
    if let Some(v) = cors_origins {
        c.cors_origins = v;
    }
    hub.crew.agui.set_config(c.clone())?;
    hub.crew.audit.record(
        None,
        "agui_listener_set",
        json!({"enabled": c.enabled, "bind": c.bind, "port": c.port, "allow_remote": c.allow_remote, "device": origin}),
    );
    crate::crew::agui::end_user::close_stranded(hub);
    Ok(get(hub))
}

/// `CrewAguiTokenCreate`
pub(crate) fn token_create(
    hub: &Hub,
    name: String,
    scopes: Vec<String>,
    crewmates: Vec<String>,
    grant: Grant,
    expires_in_days: Option<u64>,
    origin: &str,
) -> Result<Value, String> {
    let scopes = scopes
        .iter()
        .map(|s| match s.as_str() {
            "read" => Ok(Scope::Read),
            "act" => Ok(Scope::Act),
            other => Err(format!("unknown scope {other}: read or act")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    for id in crewmates.iter().filter(|c| *c != "*") {
        if hub.crew.store.load_crewmate(id).is_err() {
            return Err(format!("crewmate {id} not found"));
        }
    }
    let now = crate::crew::now_s();
    let expires = expires_in_days.map(|d| now + d.clamp(1, 3650) * 86_400);
    let (token, secret) = hub
        .crew
        .agui
        .tokens
        .create(&name, scopes, crewmates, grant, expires, now)?;
    hub.crew.audit.record(
        None,
        "agui_token_created",
        json!({"token": token.prefix, "name": token.name, "scopes": token.scopes,
               "crewmates": token.crewmates, "trusted": token.trusted, "end_users": token.end_users,
               "end_user_streams": token.end_users.then(|| token.user_streams()),
               "end_user_runs": token.end_users.then(|| token.user_runs()), "device": origin}),
    );
    Ok(json!({"token": token.public(), "secret": secret}))
}

/// `CrewAguiTokenRevoke`
pub(crate) fn token_revoke(hub: &Hub, id: &str, origin: &str) -> Result<Value, String> {
    let revoked = hub.crew.agui.tokens.revoke(id)?;
    if revoked {
        hub.crew.audit.record(
            None,
            "agui_token_revoked",
            json!({"token_id": id, "device": origin}),
        );
        // What waits for an end user of this app can no longer be answered by anyone.
        crate::crew::agui::end_user::close_stranded(hub);
    }
    Ok(json!({"revoked": revoked}))
}
