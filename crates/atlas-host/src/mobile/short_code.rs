//! A short code a person reads on one screen and types on the other, which finds the computer by itself.
//!
//! From the code a slow KDF (argon2id) makes a key pair and a second secret. The computer that offers the pairing
//! publishes a pkarr record signed by that key, through the relay iroh's address lookup uses, with where it is
//! (node id, addresses, relay) **encrypted** under the second secret. Who types the code derives the same two,
//! resolves the record, opens it, dials and proves the code in `pair`. The code never travels in clear to the lookup
//! service, and the record names nobody to who does not have it.
//!
//! The salt holds the UTC hour the code was made in, so nothing can be worked out ahead: a table of every code is
//! good for one hour and is needed whole again for the next. The reader tries its own hour and the one before.
//!
//! What an attacker needs (an estimate, not a measurement of an attack): there are 30^10 ≈ 5.9e14 codes (49 bits),
//! and each guess costs one argon2id run over 64 MiB (93 ms on one core of an M4 Pro; special hardware is faster by
//! an amount not measured here). To find one live code in its ten minutes takes half of them on average, about
//! 5e10 such cores; a whole table for one hour takes about 1.7 million core-years, and is dead with the hour.
//! Online, against the computer that shows the code, five wrong pairing tries refuse the node that made them and twenty in all end the code, and wrong
//! invite codes are limited for each connecting node and in all, without cancelling anything.

use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use iroh::{PublicKey, SecretKey};
use iroh_dns::pkarr::SignedPacket;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};
use serde::{Deserialize, Serialize};

/// How long a code and its record live.
pub const TTL: Duration = Duration::from_secs(600);

/// No `0 O 1 I L U`: what a person reads wrong, and what makes words.
const ALPHABET: &[u8] = b"23456789ABCDEFGHJKMNPQRSTVWXYZ";
const LEN: usize = 10;
const SALT: &[u8] = b"atlas short code v1";
/// The TXT name of the record.
const NAME: &str = "_atlas-code";
/// The relay iroh's `n0` address lookup publishes to and resolves from.
const PUBLIC_RELAY: &str = iroh::address_lookup::pkarr::N0_DNS_PKARR_RELAY_PROD;
/// How far two clocks may differ at the turn of an hour.
const SKEW_S: u64 = 300;
const HTTP_DEADLINE: Duration = Duration::from_secs(8);

/// What a person typed, as the 10 characters it is: case, dashes and spaces do not matter.
pub fn normalize(typed: &str) -> Option<String> {
    let code: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_ascii_uppercase())
        .collect();
    (code.len() == LEN && code.bytes().all(|b| ALPHABET.contains(&b))).then_some(code)
}

/// `K7QF2-M9XTP`.
pub fn shown(code: &str) -> String {
    let (a, b) = code.split_at(code.len() / 2);
    format!("{a}-{b}")
}

/// A new code. Fails rather than hand out a guessable one when the system has no randomness.
pub(crate) fn generate() -> std::io::Result<String> {
    // Bytes past the last whole alphabet are dropped, so every character is as likely.
    let fair = u8::MAX - u8::MAX % ALPHABET.len() as u8;
    let mut code = String::with_capacity(LEN);
    let mut bytes = [0u8; 16];
    while code.len() < LEN {
        atlas_core::sys::random_bytes(&mut bytes)?;
        for b in bytes {
            if b < fair && code.len() < LEN {
                code.push(char::from(ALPHABET[usize::from(b) % ALPHABET.len()]));
            }
        }
    }
    Ok(code)
}

/// What the code stands for: the record's signing key and the key of what is in it.
pub(crate) struct Keys {
    sign: SecretKey,
    seal: LessSafeKey,
}

/// The UTC hour of a moment in unix seconds.
pub(crate) fn hour_of(unix_s: u64) -> u64 {
    unix_s / 3600
}

/// The hours a reader tries: its own, the one before (a code made just before the hour and typed after it) and, in
/// the last minutes of an hour, the next (the other clock a little ahead).
fn hours_around(unix_s: u64) -> Vec<u64> {
    let mut hours = vec![hour_of(unix_s), hour_of(unix_s).saturating_sub(1)];
    if hour_of(unix_s + SKEW_S) != hours[0] {
        hours.push(hour_of(unix_s + SKEW_S));
    }
    hours
}

/// Takes a noticeable fraction of a second and 64 MiB on purpose: call it off the async threads.
pub(crate) fn derive(code: &str, hour: u64) -> Result<Keys, String> {
    let mut salt = SALT.to_vec();
    salt.extend_from_slice(hour.to_string().as_bytes());
    let params = Params::new(64 * 1024, 3, 1, Some(64)).map_err(|e| e.to_string())?;
    let mut out = [0u8; 64];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(code.as_bytes(), &salt, &mut out)
        .map_err(|e| e.to_string())?;
    let (sign, seal) = out.split_at(32);
    let sign = SecretKey::from_bytes(sign.try_into().map_err(|_| "short key")?);
    let seal = UnboundKey::new(&CHACHA20_POLY1305, seal).map_err(|_| "bad key")?;
    Ok(Keys {
        sign,
        seal: LessSafeKey::new(seal),
    })
}

/// [`derive`] off the async threads.
pub(crate) async fn derived(code: String, hour: u64) -> Result<Keys, String> {
    tokio::task::spawn_blocking(move || derive(&code, hour))
        .await
        .map_err(|e| e.to_string())?
}

/// Where the computer that shows a code is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub node: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addrs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
    /// `pair` (`mobile_pair_start`), `computer` (`computer_share`) or `invite` (a crew invite).
    pub kind: String,
    /// The name it gives itself.
    #[serde(default)]
    pub name: String,
    /// Unix seconds after which the record is dead, whatever a cache still serves.
    exp: u64,
}

impl Found {
    /// From `Mobile::reach`.
    pub(crate) fn of(reach: &serde_json::Value, kind: &str) -> Self {
        let text = |k: &str| reach[k].as_str().unwrap_or_default().to_string();
        Self {
            node: text("node_id"),
            addrs: reach["addrs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|a| a.as_str().map(str::to_string))
                // The record is small; the first addresses are the likely ones.
                .take(6)
                .collect(),
            relay: reach["relay_url"].as_str().map(str::to_string),
            kind: kind.to_string(),
            name: text("hostname").chars().take(48).collect(),
            exp: now_s() + TTL.as_secs(),
        }
    }
}

pub(crate) fn now_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// The record that says `found`, or with `None` the empty one that takes its place.
fn record(keys: &Keys, found: Option<&Found>) -> Result<SignedPacket, String> {
    let mut values: Vec<String> = Vec::new();
    if let Some(found) = found {
        let mut sealed = serde_json::to_vec(found).map_err(|e| e.to_string())?;
        let mut nonce = [0u8; NONCE_LEN];
        atlas_core::sys::random_bytes(&mut nonce).map_err(|e| e.to_string())?;
        keys.seal
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(SALT),
                &mut sealed,
            )
            .map_err(|_| "could not seal")?;
        let text = B64.encode([&nonce[..], &sealed[..]].concat());
        // A TXT string holds 255 bytes: numbered pieces.
        values = text
            .as_bytes()
            .chunks(200)
            .enumerate()
            .map(|(i, c)| format!("{i}:{}", String::from_utf8_lossy(c)))
            .collect();
    }
    let ttl = 30;
    SignedPacket::from_txt_strings(&keys.sign, NAME, values, ttl).map_err(|e| e.to_string())
}

/// What `packet` says, when it is alive and was sealed with these keys.
fn open(keys: &Keys, packet: &SignedPacket) -> Option<Found> {
    let mut pieces: Vec<(usize, String)> = packet
        .txt_records(NAME)
        .iter()
        .filter_map(|v| {
            let (i, piece) = v.split_once(':')?;
            Some((i.parse().ok()?, piece.to_string()))
        })
        .collect();
    pieces.sort_unstable();
    let text: String = pieces.into_iter().map(|(_, p)| p).collect();
    let mut bytes = B64.decode(text).ok()?;
    let sealed = bytes.get_mut(NONCE_LEN..)?.to_vec();
    let nonce: [u8; NONCE_LEN] = bytes.get(..NONCE_LEN)?.try_into().ok()?;
    let mut sealed = sealed;
    let plain = keys
        .seal
        .open_in_place(
            Nonce::assume_unique_for_key(nonce),
            Aad::from(SALT),
            &mut sealed,
        )
        .ok()?;
    let found: Found = serde_json::from_slice(plain).ok()?;
    // The computer that shows the code is what refuses an old one; a reader whose clock is ahead still finds it.
    (found.exp + 3600 > now_s()).then_some(found)
}

/// Why a code found nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miss {
    /// No record under it: wrong, used, replaced or past its time, or the other computer's Atlas publishes none.
    Unknown,
    /// The lookup service was not reached: no internet here.
    Offline,
}

/// Where records are kept.
#[derive(Debug, Clone, Default)]
pub enum Rendezvous {
    /// Nowhere: no short codes (relays off).
    #[default]
    Off,
    /// The public pkarr relay.
    Public,
    /// A folder, one file for each key: what tests use instead of the public relay.
    Dir(PathBuf),
}

impl Rendezvous {
    pub fn on(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// What a process started with no relays is told to use instead (`ATLAS_RENDEZVOUS_DIR`: agent instances and
    /// tests never publish to the public relay).
    pub fn from_env(relay: bool) -> Self {
        match std::env::var_os("ATLAS_RENDEZVOUS_DIR") {
            Some(d) if !d.is_empty() => Self::Dir(d.into()),
            _ if relay => Self::Public,
            _ => Self::Off,
        }
    }

    fn url(key: PublicKey) -> String {
        format!("{PUBLIC_RELAY}/{}", key.to_z32())
    }

    async fn put(&self, packet: &SignedPacket) -> Result<(), Miss> {
        match self {
            Self::Off => Err(Miss::Offline),
            Self::Dir(dir) => {
                let file = dir.join(packet.public_key().to_z32());
                crate::paths::write_private(&file, packet.as_bytes()).map_err(|_| Miss::Offline)
            }
            Self::Public => {
                let res = http()?
                    .put(Self::url(packet.public_key()))
                    .body(packet.to_relay_payload())
                    .send()
                    .await
                    .map_err(|_| Miss::Offline)?;
                res.status().is_success().then_some(()).ok_or(Miss::Offline)
            }
        }
    }

    async fn get(&self, key: PublicKey) -> Result<SignedPacket, Miss> {
        match self {
            Self::Off => Err(Miss::Offline),
            Self::Dir(dir) => {
                // tree-access: a folder of hostd's own that stands for the relay in tests; the name is a key in z-base-32
                let bytes = std::fs::read(dir.join(key.to_z32())).map_err(|_| Miss::Unknown)?;
                SignedPacket::from_bytes(&bytes).map_err(|_| Miss::Unknown)
            }
            Self::Public => {
                let res = http()?
                    .get(Self::url(key))
                    .send()
                    .await
                    .map_err(|_| Miss::Offline)?;
                if !res.status().is_success() {
                    return Err(Miss::Unknown);
                }
                let body = res.bytes().await.map_err(|_| Miss::Offline)?;
                SignedPacket::from_relay_payload(&key, &body).map_err(|_| Miss::Unknown)
            }
        }
    }

    /// Publish `found` under `keys`; `None` takes the record back (the relay keeps the newest one).
    pub(crate) async fn publish(&self, keys: &Keys, found: Option<&Found>) -> Result<(), Miss> {
        let packet = record(keys, found).map_err(|_| Miss::Offline)?;
        self.put(&packet).await
    }

    pub(crate) async fn resolve(&self, keys: &Keys) -> Result<Found, Miss> {
        let packet = self.get(keys.sign.public()).await?;
        open(keys, &packet).ok_or(Miss::Unknown)
    }

    /// Who shows `code` (already [`normalize`]d).
    pub async fn find(&self, code: &str) -> Result<Found, Miss> {
        self.find_at(code, now_s()).await
    }

    /// [`find`](Self::find) by a reader whose clock says `unix_s`.
    async fn find_at(&self, code: &str, unix_s: u64) -> Result<Found, Miss> {
        for hour in hours_around(unix_s) {
            let keys = derived(code.to_string(), hour)
                .await
                .map_err(|_| Miss::Unknown)?;
            match self.resolve(&keys).await {
                Err(Miss::Unknown) => {}
                other => return other,
            }
        }
        Err(Miss::Unknown)
    }
}

fn http() -> Result<reqwest::Client, Miss> {
    // reqwest is built without a TLS provider of its own.
    let _ = rustls::crypto::ring::default_provider().install_default();
    reqwest::Client::builder()
        .timeout(HTTP_DEADLINE)
        .build()
        .map_err(|_| Miss::Offline)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(node: &str) -> Found {
        Found::of(
            &serde_json::json!({"node_id": node, "addrs": ["127.0.0.1:4433"], "hostname": "box"}),
            "computer",
        )
    }

    #[test]
    fn a_code_has_no_look_alikes_and_is_read_whatever_the_case_and_dash() {
        for _ in 0..50 {
            let code = generate().unwrap();
            assert_eq!(code.len(), 10, "{code}");
            assert!(!code.contains(['0', 'O', '1', 'I', 'L', 'U']), "{code}");
            assert_eq!(normalize(&shown(&code).to_lowercase()), Some(code));
        }
        for bad in [
            "123456",
            "K7QF-2M9",
            "K7QF-2M9XX",
            "K7QF-2M9O",
            "ABCD-EFGH-JKMN-PQRS",
        ] {
            assert_eq!(normalize(bad), None, "{bad}");
        }
    }

    /// The store stands for the public relay: what it holds is all a stranger sees.
    #[tokio::test]
    async fn only_the_code_finds_the_computer_and_the_record_says_nothing_without_it() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Rendezvous::Dir(tmp.path().to_path_buf());
        let hour = hour_of(now_s());
        let (a, b) = (
            derive("K7QF2M9XTP", hour).unwrap(),
            derive("ABCDEFGHJK", hour).unwrap(),
        );
        let node_a = SecretKey::generate().public().to_string();
        let node_b = SecretKey::generate().public().to_string();
        store.publish(&a, Some(&found(&node_a))).await.unwrap();
        store.publish(&b, Some(&found(&node_b))).await.unwrap();
        // Two computers offering at once do not mix.
        assert_eq!(store.find("K7QF2M9XTP").await.unwrap().node, node_a);
        assert_eq!(store.find("ABCDEFGHJK").await.unwrap().node, node_b);
        assert_eq!(store.find("K7QF2M9XTQ").await.unwrap_err(), Miss::Unknown);
        for file in std::fs::read_dir(tmp.path()).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            let text = String::from_utf8_lossy(&bytes);
            for secret in [
                "K7QF2M9X",
                "K7QF-2M9X",
                &node_a,
                &node_b,
                "127.0.0.1",
                "box",
            ] {
                assert!(!text.contains(secret), "{secret} is in clear");
            }
        }
        // Taken back (used, replaced, cancelled), or past its time.
        store.publish(&a, None).await.unwrap();
        assert_eq!(store.find("K7QF2M9XTP").await.unwrap_err(), Miss::Unknown);
        let dead = Found {
            exp: now_s() - 3601,
            ..found(&node_b)
        };
        store.publish(&b, Some(&dead)).await.unwrap();
        assert_eq!(store.find("ABCDEFGHJK").await.unwrap_err(), Miss::Unknown);
    }

    /// Keys worked out for one hour open nothing published in another: there is nothing to prepare.
    #[tokio::test]
    async fn a_table_made_for_one_hour_finds_nothing_in_the_next() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Rendezvous::Dir(tmp.path().to_path_buf());
        let hour = hour_of(now_s());
        let table = derive("K7QF2M9XTP", hour).unwrap();
        let next = derive("K7QF2M9XTP", hour + 1).unwrap();
        let node = SecretKey::generate().public().to_string();
        store.publish(&next, Some(&found(&node))).await.unwrap();
        assert_eq!(store.resolve(&table).await.unwrap_err(), Miss::Unknown);
    }

    #[tokio::test]
    async fn a_code_made_just_before_the_hour_is_found_after_it_and_not_two_hours_later() {
        let tmp = tempfile::tempdir().unwrap();
        let store = Rendezvous::Dir(tmp.path().to_path_buf());
        let turn = (hour_of(now_s()) + 1) * 3600;
        let keys = derive("K7QF2M9XTP", hour_of(turn - 10)).unwrap();
        let node = SecretKey::generate().public().to_string();
        store.publish(&keys, Some(&found(&node))).await.unwrap();
        for reader in [turn - 10, turn + 10] {
            let got = store.find_at("K7QF2M9XTP", reader).await.unwrap();
            assert_eq!(got.node, node);
        }
        let late = store.find_at("K7QF2M9XTP", turn + 3600 + 10).await;
        assert_eq!(late.unwrap_err(), Miss::Unknown);
        // The reader's clock a few seconds behind, the code made just after the hour.
        let keys = derive("ABCDEFGHJK", hour_of(turn + 5)).unwrap();
        store.publish(&keys, Some(&found(&node))).await.unwrap();
        assert!(store.find_at("ABCDEFGHJK", turn - 5).await.is_ok());
    }

    #[test]
    #[ignore = "a number for the module doc: run by hand with --nocapture"]
    fn what_one_derivation_costs() {
        let started = std::time::Instant::now();
        for i in 0..5 {
            derive("K7QF2M9XTP", i).unwrap();
        }
        println!("argon2id: {:?} a derivation", started.elapsed() / 5);
    }

    /// The real relay, with a throwaway key and code: publish, find, expire, take back.
    #[tokio::test]
    #[ignore = "publishes to the public pkarr relay: run by hand, once, when the record changes"]
    async fn the_public_relay_carries_the_record() {
        let code = generate().unwrap();
        let keys = derived(code.clone(), hour_of(now_s())).await.unwrap();
        let node = SecretKey::generate().public().to_string();
        let at = Rendezvous::Public;
        at.publish(&keys, Some(&found(&node)))
            .await
            .expect("publish");
        let got = at.find(&code).await.expect("find");
        println!(
            "relay: published and found, node matches: {}",
            got.node == node
        );
        assert_eq!(got.node, node);
        let dead = Found {
            exp: now_s() - 3601,
            ..found(&node)
        };
        tokio::time::sleep(Duration::from_secs(2)).await;
        at.publish(&keys, Some(&dead)).await.expect("publish dead");
        assert_eq!(at.find(&code).await.unwrap_err(), Miss::Unknown);
        println!("relay: a record past its time is not found");
        tokio::time::sleep(Duration::from_secs(2)).await;
        at.publish(&keys, None).await.expect("take back");
        assert_eq!(at.resolve(&keys).await.unwrap_err(), Miss::Unknown);
        println!("relay: taken back");
    }
}
