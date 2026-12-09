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

/// `CrewAguiEngineSet`
pub(crate) fn engine_set(hub: &Hub, a: EngineSet, origin: &str) -> Result<Value, String> {
    if origin.starts_with("crewmate:") {
        return Err("an agent cannot choose where its crewmate's prompts go".into());
    }
    crewmate_with_agui(hub, &a.id)?;
    let dir = hub.crew.store.crewmate_dir(&a.id);
    let before = config::load_config(&dir).ok();
    let mut c = before
        .clone()
        .unwrap_or_else(|| config::Config::new(a.url.clone()));
    c.url = a.url;
    match a.auth {
        None => {}
        Some(Value::Null) => c.auth = None,
        Some(v) => {
            let auth: Auth = serde_json::from_value(v)
                .map_err(|e| format!("auth must be {{header, scheme?, secret}}: {e}"))?;
            c.auth = Some(auth);
        }
    }
    if let Some(t) = a.tools {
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
    c.validate(*hub.agents.port.lock())?;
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
