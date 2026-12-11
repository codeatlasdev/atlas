//! What never reaches the audit file: the values of a crewmate's secrets and the hook token
//! (`[secret:NAME]`), and strings longer than [`super::MAX_STRING`] (cut, with a marker).

use serde_json::Value;

use super::MAX_STRING;
use crate::crew::store::CrewStore;

/// A value shorter than this is not treated as a secret: replacing `1` or an empty string would
/// blank every digit of the log, and nobody guards a token that short.
const MIN_SECRET_LEN: usize = 4;

/// A line of a multi-line secret (a PEM) shorter than this is not matched alone: `-----END-----` style boilerplate
/// would blank every key block in a log. The body lines of a key are longer.
const MIN_LINE_LEN: usize = 16;

/// `(name, value)` of the crewmate's secrets (both files, its group's too, revoked ones included) and of what hostd
/// minted for it, longest value first so one that contains another is replaced whole. A value that spans lines (a PEM)
/// is also matched line by line.
pub(super) fn secrets_of(
    store: &CrewStore,
    crewmate_id: &str,
    minted: Vec<(String, String)>,
) -> Vec<(String, String)> {
    let mut v = store.secret_values(crewmate_id);
    v.extend(minted);
    let lines: Vec<(String, String)> = v
        .iter()
        .filter(|(_, val)| val.contains('\n'))
        .flat_map(|(name, val)| {
            val.lines()
                .map(str::trim)
                .filter(|l| l.len() >= MIN_LINE_LEN)
                .map(|l| (name.clone(), l.to_string()))
                .collect::<Vec<_>>()
        })
        .collect();
    v.extend(lines);
    // The crewmate's own hook token (an isolated agent has it in its environment).
    if let Some(t) = store.hook_token_of(crewmate_id) {
        v.push(("hook_token".to_string(), t));
    }
    v.sort_by_key(|(_, val)| std::cmp::Reverse(val.len()));
    v
}

/// The hook token of this hostd run, from the endpoint file the hook server wrote (`""` when absent).
pub(super) fn hook_token(base: &std::path::Path) -> String {
    std::fs::read_to_string(crate::paths::hook_endpoint(base))
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("ATLAS_HOOK_TOKEN="))
        .unwrap_or_default()
        .to_string()
}

/// Replace every secret and the hook token in `v`, and cap every string.
pub(super) fn scrub(v: &mut Value, secrets: &[(String, String)], hook_token: &str) {
    match v {
        Value::String(s) => *s = scrub_str(s, secrets, hook_token),
        Value::Array(a) => a.iter_mut().for_each(|x| scrub(x, secrets, hook_token)),
        Value::Object(m) => {
            // Keys can carry a value too (a header map keyed by the token); rebuild with clean keys.
            let old = std::mem::take(m);
            for (k, mut x) in old {
                scrub(&mut x, secrets, hook_token);
                m.insert(scrub_str(&k, secrets, hook_token), x);
            }
        }
        _ => {}
    }
}

fn scrub_str(s: &str, secrets: &[(String, String)], hook_token: &str) -> String {
    cap(replace_secrets(s, secrets, hook_token))
}

/// `s` with the secrets and the hook token replaced and nothing cut: for text that crosses to another agent, where a cut
/// would be a lie about what was said (the audit's own strings are cut by [`cap`]).
pub(super) fn replace_secrets(s: &str, secrets: &[(String, String)], hook_token: &str) -> String {
    let mut out = s.to_string();
    for (name, value) in secrets {
        if value.len() >= MIN_SECRET_LEN && out.contains(value.as_str()) {
            out = out.replace(value.as_str(), &format!("[secret:{name}]"));
        }
    }
    if hook_token.len() >= MIN_SECRET_LEN && out.contains(hook_token) {
        out = out.replace(hook_token, "[secret:hook_token]");
    }
    out
}

/// Cut `s` to [`MAX_STRING`] bytes on a character boundary and say how much there was.
fn cap(s: String) -> String {
    if s.len() <= MAX_STRING {
        return s;
    }
    let mut end = MAX_STRING;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… [truncated, {} bytes in all]", &s[..end], s.len())
}

/// Whether any string of `v` (a value or a key) holds one of `secrets` or the hook token, as it is now. `prev_hash`
/// is a hash, not text: a 4-digit secret must never be found inside it.
pub(super) fn holds_secret(v: &Value, secrets: &[(String, String)], hook_token: &str) -> bool {
    let hit = |s: &str| {
        secrets
            .iter()
            .any(|(_, val)| val.len() >= MIN_SECRET_LEN && s.contains(val.as_str()))
            || (hook_token.len() >= MIN_SECRET_LEN && s.contains(hook_token))
    };
    match v {
        Value::String(s) => hit(s),
        Value::Array(a) => a.iter().any(|x| holds_secret(x, secrets, hook_token)),
        Value::Object(m) => m
            .iter()
            .any(|(k, x)| hit(k) || (k != "prev_hash" && holds_secret(x, secrets, hook_token))),
        _ => false,
    }
}
