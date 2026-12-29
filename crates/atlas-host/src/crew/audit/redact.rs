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

/// What of an agent env variable is secret, by its name: provider keys and tokens, not a model name or a base URL (which
/// are configuration, and would damage every audit line they appear in).
enum Secret {
    /// The whole value.
    Value,
    /// A `*_URL` / `*_DSN`: only the `user:pass@` part of the address.
    Userinfo,
    Nothing,
}

fn secret_of<'a>(name: &str, value: &'a str) -> Option<&'a str> {
    // Whole words, so GIT_AUTHOR_NAME, BYPASS_X and KEYBOARD_X are configuration and OPENAI_APIKEY, GH_PAT and
    // DB_PASSWORD are secrets. PATH is not a PAT. A word that ends in KEY, TOKEN or SECRET (AUTHTOKEN, SECRETKEY,
    // CLIENTSECRET) is one too, and a WEBHOOK address is a credential in itself.
    const WORDS: &[&str] = &[
        "PASS",
        "PASSWORD",
        "PASSWD",
        "CRED",
        "CREDS",
        "CREDENTIAL",
        "CREDENTIALS",
        "AUTH",
        "AUTHORIZATION",
        "PAT",
        "WEBHOOK",
    ];
    const ENDINGS: &[&str] = &["KEY", "TOKEN", "SECRET"];
    let upper = name.to_ascii_uppercase();
    let mut words = upper.split('_');
    let kind = if words
        .clone()
        .any(|w| WORDS.contains(&w) || ENDINGS.iter().any(|e| w.ends_with(e)))
    {
        Secret::Value
    } else if matches!(words.next_back(), Some("URL" | "DSN" | "URI")) {
        Secret::Userinfo
    } else {
        Secret::Nothing
    };
    match kind {
        Secret::Value => Some(value),
        Secret::Userinfo => {
            let rest = &value[value.find("://")? + 3..];
            let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
            authority.rsplit_once('@').map(|(userinfo, _)| userinfo)
        }
        Secret::Nothing => None,
    }
}

/// What the agent env files held when last read: their names, sizes and times, and the secrets they gave.
type EnvSnapshot = (
    Vec<(std::path::PathBuf, u64, Option<std::time::SystemTime>)>,
    Vec<(String, String)>,
);

/// The most of an env file that is redacted from.
const MAX_ENV: u64 = 4 << 20;

/// An env file, or what it starts with when it is over its limit: skipped whole, its secrets would be written out.
fn read_secrets(path: &std::path::Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(MAX_ENV + 1)
        .read_to_end(&mut out)
        .ok()?;
    if out.len() as u64 > MAX_ENV {
        out.truncate(MAX_ENV as usize);
        // i18n-ignore: log
        eprintln!("atlas crew: {}", crate::care::limits::over(path, MAX_ENV));
    }
    Some(out)
}

/// `(name, value)` of the secret-named variables of the per-agent env files (`<hostd dir>/agent-env/<agent>.env`):
/// provider keys that reach every engine of every crewmate. A value too short to be a secret is left out, as
/// everywhere else. The files are read again only when one changed (their size and time), not once per scrubbed line.
pub(super) fn agent_env_secrets(base: &std::path::Path) -> Vec<(String, String)> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, EnvSnapshot>>,
    > = std::sync::OnceLock::new();
    let Ok(dir) = std::fs::read_dir(base.join("agent-env")) else {
        return vec![];
    };
    let mut files: Vec<_> = dir
        .flatten()
        .filter_map(|f| {
            let m = f.metadata().ok()?;
            Some((f.path(), m.len(), m.modified().ok()))
        })
        .collect();
    files.sort();
    let cache = CACHE.get_or_init(Default::default);
    if let Some((sig, secrets)) = cache.lock().ok().and_then(|c| c.get(base).cloned())
        && sig == files
    {
        return secrets;
    }
    let mut v = vec![];
    for (path, _, _) in &files {
        let Some(bytes) = read_secrets(path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        for line in text.lines().map(str::trim) {
            if line.starts_with('#') {
                continue;
            }
            if let Some((k, val)) = line.split_once('=') {
                let (k, val) = (k.trim(), val.trim().trim_matches('"'));
                if let Some(secret) = secret_of(k, val)
                    && secret.len() >= MIN_SECRET_LEN
                {
                    v.push((k.to_string(), secret.to_string()));
                }
            }
        }
    }
    if let Ok(mut c) = cache.lock() {
        c.insert(base.to_path_buf(), (files, v.clone()));
    }
    v
}

/// The values `replace_secrets` would replace, with the hook token of this hostd run, as `(name, value)`: what a stream
/// that scrubs text as it is written (`crew::stream`) must keep out of a chunk. Values too short to count are left out.
pub(super) fn guarded(mut v: Vec<(String, String)>, hook_token: &str) -> Vec<(String, String)> {
    if hook_token.len() >= MIN_SECRET_LEN {
        v.push(("hook_token".to_string(), hook_token.to_string()));
    }
    v.retain(|(_, value)| value.len() >= MIN_SECRET_LEN);
    v
}

/// The hook token of this hostd run, from the endpoint file the hook server wrote (`""` when absent).
pub(super) fn hook_token(base: &std::path::Path) -> String {
    crate::care::limits::read_text(&crate::paths::hook_endpoint(base), 64 << 10)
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

#[cfg(unix)]
impl super::Audit {
    /// The values the crewmate's outputs must not carry now, for what hides them by itself (a held turn's journal).
    pub(crate) fn values_to_hide(&self, crewmate: &str) -> Vec<String> {
        self.secrets(crewmate).into_iter().map(|(_, v)| v).collect()
    }

    /// A digest of the secrets the crewmate was given: a change means one was set, replaced or revoked.
    pub(crate) fn secrets_digest(&self, crewmate: &str) -> String {
        let given = secrets_of(&self.store, crewmate, vec![]);
        super::digest(&format!("{given:?}"))
    }
}

#[cfg(test)]
mod limit_tests {
    /// Over its limit, the file is still redacted from: skipping it whole would write its secrets out.
    #[test]
    fn an_env_file_over_its_limit_still_gives_the_secrets_it_starts_with() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("agent-env")).unwrap();
        let text = format!(
            "OPENAI_API_KEY=sk-test-0123456789abcdef\n#{}\n",
            " ".repeat(5 << 20)
        );
        std::fs::write(d.path().join("agent-env/x.env"), text).unwrap();
        let found = super::agent_env_secrets(d.path());
        assert_eq!(found.len(), 1, "{found:?}");
    }
}
