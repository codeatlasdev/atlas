//! Asking the provider whether an API key works, before it is kept: "key refused (not added, reason shown)". The one
//! request is a list of models, which costs nothing and every key can make.

use std::time::Duration;

/// Which provider answers for a key.
#[derive(Debug, Clone, Copy)]
pub(crate) enum KeyCheck {
    Anthropic,
    OpenAi,
}

/// Why a key was not kept.
#[derive(Debug, PartialEq)]
pub(crate) enum Refused {
    /// Nothing but spaces.
    Empty,
    /// Longer than any key ([`super::MAX_KEY`]).
    Long,
    /// The provider answered with this status (401, 403): it does not accept the key.
    Rejected(u16),
    /// The provider could not be asked (offline, a timeout, an error of its own): nothing is known of the key.
    Unreachable,
}

/// Test-only: where the check goes instead of the provider (a fake HTTP server of the test's own).
#[cfg(test)]
pub(crate) static TEST_BASE: crate::crew::test_scope::PerRuntime<String> =
    crate::crew::test_scope::PerRuntime::new();

fn base(check: KeyCheck) -> String {
    #[cfg(test)]
    if let Some(b) = TEST_BASE.get() {
        return b;
    }
    match check {
        KeyCheck::Anthropic => "https://api.anthropic.com".to_string(),
        KeyCheck::OpenAi => "https://api.openai.com".to_string(),
    }
}

/// `Ok` when the provider accepts `key`.
pub(crate) async fn validate(check: KeyCheck, key: &str) -> Result<(), Refused> {
    if key.trim().is_empty() {
        return Err(Refused::Empty);
    }
    if key.len() > super::MAX_KEY {
        return Err(Refused::Long);
    }
    // The ring provider, so `rustls-no-provider` works (the push and GitHub clients do the same).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = reqwest::Client::builder()
        // A redirect would carry the key to another place.
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .user_agent(concat!("atlas-hostd/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|_| Refused::Unreachable)?;
    let url = format!("{}/v1/models", base(check));
    let req = match check {
        KeyCheck::Anthropic => client
            .get(url)
            .header("x-api-key", key.trim())
            .header("anthropic-version", "2023-06-01"),
        KeyCheck::OpenAi => client.get(url).bearer_auth(key.trim()),
    };
    match req.send().await {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) if matches!(r.status().as_u16(), 401 | 403) => {
            Err(Refused::Rejected(r.status().as_u16()))
        }
        _ => Err(Refused::Unreachable),
    }
}
