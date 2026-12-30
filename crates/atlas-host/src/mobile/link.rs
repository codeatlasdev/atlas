//! The link that pairs another device with this hostd, from a `mobile_pair_start` reply.

use serde_json::Value;

/// The pairing link a phone scans, from a `mobile_pair_start` reply:
/// `atlas-mobile://pair?node=<id>&code=<code>&name=<host>[&addr=ip:port…][&relay=url]`. The code is not what
/// protects the link (the iroh keys are); it proves the phone was in front of the screen that showed it. The
/// desktop's `pairUrl` (`apps/desktop/src/lib/settings/mobile.ts`) builds the same link; a fixture pins both.
pub fn pair_url(start: &Value) -> Result<String, String> {
    link_of("atlas-mobile://pair", start)
}

/// The link another computer of this person pastes. A scheme of its own: the phone app does not open it.
pub(crate) fn computer_url(start: &Value) -> Result<String, String> {
    link_of("atlas-computer://pair", start)
}

fn link_of(base: &str, start: &Value) -> Result<String, String> {
    let field = |k: &str| {
        start[k]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| format!("pairing reply has no {k}"))
    };
    let mut q = url::form_urlencoded::Serializer::new(String::new());
    q.append_pair("node", field("node_id")?)
        .append_pair("code", field("code")?)
        .append_pair("name", start["hostname"].as_str().unwrap_or_default());
    for a in start["addrs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        q.append_pair("addr", a);
    }
    if let Some(r) = start["relay_url"].as_str() {
        q.append_pair("relay", r);
    }
    Ok(format!("{base}?{}", q.finish()))
}
