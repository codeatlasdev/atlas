//! References between services (#873): `${api.url}` in a service's `env:` or `command:` (and an action's
//! `command:`) becomes the address `api` has in this run, and every service gets `ATLAS_URL_<SERVICE>` for each
//! service with a port. Expanded when the process starts, from the run's own addresses, so a worktree, a reload or the
//! proxy changes the value with no file edit.
//!
//! Only `${<service>.<field>}` is a reference: a shell variable cannot contain a dot, so `${HOME}` in a command is
//! left to the shell.

use std::collections::HashMap;

use atlas_core::address::ServiceAddress;

/// What a reference can ask for.
pub const FIELDS: &[&str] = &["url", "port", "host", "internal_url"];
/// The service a reference names when it means the one it is written in.
pub const SELF: &str = "self";

/// One `${service.field}` found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub service: String,
    pub field: String,
    /// The whole `${…}`, for messages.
    pub text: String,
}

/// Every `${name.field}` in `text`, in order. `name` and `field` are identifiers (`[A-Za-z0-9_-]`, the field
/// without `-`); anything else between `${` and `}` is not a reference.
pub fn references(text: &str) -> Vec<Reference> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        rest = &rest[i + 2..];
        let Some(end) = rest.find('}') else { break };
        let inner = &rest[..end];
        let Some((service, field)) = inner.split_once('.').filter(|(s, f)| {
            !s.is_empty()
                && !f.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
                && f.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        }) else {
            // Not a reference: scan on from just after this `${`, so a reference inside is still found.
            continue;
        };
        out.push(Reference {
            service: service.to_string(),
            field: field.to_string(),
            text: format!("${{{inner}}}"),
        });
        rest = &rest[end + 1..];
    }
    out
}

/// `field` of `address`, or `None` when the service has no such value (no port for `url`).
fn value(address: &ServiceAddress, field: &str) -> Option<String> {
    match field {
        "url" => address.url.clone(),
        "port" => address.port.map(|p| p.to_string()),
        "host" => Some(address.hostname.clone()),
        "internal_url" => address.port.map(|p| format!("http://127.0.0.1:{p}")),
        _ => None,
    }
}

/// `text` with every reference it can resolve replaced. `own` is the service the text belongs to (for `self.`);
/// a reference that resolves to nothing stays as written (validation reports it before a run starts).
pub fn expand(
    text: &str,
    own: Option<&str>,
    addresses: &HashMap<String, ServiceAddress>,
) -> String {
    let mut out = text.to_string();
    for r in references(text) {
        let name = if r.service == SELF {
            own
        } else {
            Some(r.service.as_str())
        };
        if let Some(v) = name
            .and_then(|n| addresses.get(n))
            .and_then(|a| value(a, &r.field))
        {
            out = out.replace(&r.text, &v);
        }
    }
    out
}

/// The variable a service's URL is injected under: `api-gateway` gives `ATLAS_URL_API_GATEWAY`.
pub fn env_suffix(service: &str) -> String {
    service
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

/// What every service gets: `ATLAS_URL_<NAME>` and `ATLAS_INTERNAL_URL_<NAME>` for each service with a port, and
/// `ATLAS_URL` / `ATLAS_INTERNAL_URL` for `own` itself.
pub fn peer_env(own: &str, addresses: &HashMap<String, ServiceAddress>) -> Vec<(String, String)> {
    // A suffix two services share is ambiguous: neither gets it (`atlas config check` warns).
    let mut uses: HashMap<String, usize> = HashMap::new();
    for (name, a) in addresses {
        if a.port.is_some() {
            *uses.entry(env_suffix(name)).or_default() += 1;
        }
    }
    let mut out = Vec::new();
    for (name, a) in addresses {
        let (Some(url), Some(internal)) = (value(a, "url"), value(a, "internal_url")) else {
            continue;
        };
        let suffix = env_suffix(name);
        if uses[&suffix] > 1 {
            if name == own {
                out.push(("ATLAS_URL".to_string(), url));
                out.push(("ATLAS_INTERNAL_URL".to_string(), internal));
            }
            continue;
        }
        if name == own {
            out.push(("ATLAS_URL".to_string(), url.clone()));
            out.push(("ATLAS_INTERNAL_URL".to_string(), internal.clone()));
        }
        out.push((format!("ATLAS_URL_{suffix}"), url));
        out.push((format!("ATLAS_INTERNAL_URL_{suffix}"), internal));
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn addresses() -> HashMap<String, ServiceAddress> {
        let a = |host: &str, port: Option<u16>, url: Option<&str>| ServiceAddress {
            hostname: host.into(),
            port,
            url: url.map(str::to_string),
        };
        HashMap::from([
            (
                "api".to_string(),
                a(
                    "api.shop.localhost",
                    Some(20001),
                    Some("http://api.shop.localhost:7980"),
                ),
            ),
            (
                "api-gateway".to_string(),
                a(
                    "api-gateway.shop.localhost",
                    Some(20002),
                    Some("http://localhost:20002"),
                ),
            ),
            ("worker".to_string(), a("worker.shop.localhost", None, None)),
        ])
    }

    #[test]
    fn references_are_service_dot_field_and_shell_variables_are_left_alone() {
        let got: Vec<(String, String)> = references(
            "curl ${api.url}/x ${HOME} ${api-gateway.port} $${not.closed ${self.host} ${a.b c}",
        )
        .into_iter()
        .map(|r| (r.service, r.field))
        .collect();
        assert_eq!(
            got,
            [
                ("api".into(), "url".into()),
                ("api-gateway".into(), "port".into()),
                ("self".into(), "host".into()),
            ]
        );
    }

    #[test]
    fn expand_resolves_each_field_and_self_and_leaves_what_it_cannot() {
        let a = addresses();
        assert_eq!(
            expand(
                "${api.url}|${api.port}|${api.host}|${api.internal_url}",
                None,
                &a
            ),
            "http://api.shop.localhost:7980|20001|api.shop.localhost|http://127.0.0.1:20001"
        );
        assert_eq!(
            expand("PORT=${self.port}", Some("api-gateway"), &a),
            "PORT=20002"
        );
        assert_eq!(
            expand("${worker.url} ${nope.url} $HOME", Some("api"), &a),
            "${worker.url} ${nope.url} $HOME"
        );
    }

    #[test]
    fn every_service_gets_peer_urls_and_its_own_as_atlas_url() {
        let env: HashMap<String, String> = peer_env("api", &addresses()).into_iter().collect();
        assert_eq!(env["ATLAS_URL"], "http://api.shop.localhost:7980");
        assert_eq!(env["ATLAS_INTERNAL_URL"], "http://127.0.0.1:20001");
        assert_eq!(env["ATLAS_URL_API_GATEWAY"], "http://localhost:20002");
        assert_eq!(env["ATLAS_INTERNAL_URL_API"], "http://127.0.0.1:20001");
        assert!(
            !env.contains_key("ATLAS_URL_WORKER"),
            "a service without a port has no URL"
        );
    }

    #[test]
    fn names_that_share_a_variable_get_none_but_keep_their_own_atlas_url() {
        let mut a = addresses();
        let b = a["api-gateway"].clone();
        a.insert(
            "api_gateway".into(),
            ServiceAddress {
                port: Some(20009),
                url: Some("http://localhost:20009".into()),
                ..b
            },
        );
        let env: HashMap<String, String> = peer_env("api_gateway", &a).into_iter().collect();
        assert!(
            !env.contains_key("ATLAS_URL_API_GATEWAY"),
            "ambiguous: {env:?}"
        );
        assert_eq!(env["ATLAS_URL"], "http://localhost:20009");
        assert_eq!(env["ATLAS_URL_API"], "http://api.shop.localhost:7980");
    }
}
