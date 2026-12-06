//! HTTPS for the local proxy (#875): a local certificate authority and a certificate per hostname, issued when a
//! browser first asks for the name (TLS SNI).
//!
//! The CA lives in `~/.atlas/proxy/ca.pem` and `ca-key.pem` (owner-only). It is name-constrained to `localhost`, so even
//! a stolen key cannot sign a certificate a browser would accept for a real domain. Nothing trusts it until a person runs
//! `atlas proxy trust`; until then the proxy still answers https, and URLs stay `http://`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use rcgen::{
    BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, GeneralSubtree, IsCa,
    Issuer, KeyPair, KeyUsagePurpose, NameConstraints,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

const CA_NAME: &str = "Atlas local CA";
/// How long the CA is valid.
const CA_DAYS: u64 = 3650;
/// How long a host certificate is valid: under the 398 days browsers accept for a server certificate.
const LEAF_DAYS: u64 = 397;
const DAY: Duration = Duration::from_secs(86_400);

/// The local CA: its certificate (what `atlas proxy trust` installs) and what signs host certificates.
pub struct Ca {
    cert_der: CertificateDer<'static>,
    issuer: Issuer<'static, KeyPair>,
}

/// The CA's parameters. Rebuilt the same way to sign with a CA loaded from disk: the issuer only needs its name, key
/// identifier method and key usages, and these never change.
fn ca_params() -> CertificateParams {
    let mut p = CertificateParams::default();
    p.distinguished_name.push(DnType::CommonName, CA_NAME);
    p.distinguished_name.push(DnType::OrganizationName, "Atlas");
    p.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
    p.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    p.name_constraints = Some(NameConstraints {
        permitted_subtrees: vec![GeneralSubtree::DnsName("localhost".into())],
        excluded_subtrees: Vec::new(),
    });
    p
}

impl Ca {
    /// The CA in `dir` (`ca.pem`, `ca-key.pem`), created on first use.
    pub fn load_or_create(dir: &Path) -> std::io::Result<Self> {
        let (cert, key) = (atlas_core::proxy::ca_cert_path(dir), dir.join("ca-key.pem"));
        if let (Ok(cert_pem), Ok(key_pem)) = (
            std::fs::read_to_string(&cert),
            std::fs::read_to_string(&key),
        ) {
            return Self::from_pem(&cert_pem, &key_pem);
        }
        let key_pair = KeyPair::generate().map_err(std::io::Error::other)?;
        let mut params = ca_params();
        let now = SystemTime::now();
        params.not_before = (now - DAY).into();
        params.not_after = (now + DAY * CA_DAYS as u32).into();
        let ca = params
            .self_signed(&key_pair)
            .map_err(std::io::Error::other)?;
        std::fs::create_dir_all(dir)?;
        atlas_core::fs::write_atomic(
            &key,
            key_pair.serialize_pem().as_bytes(),
            atlas_core::fs::Mode::OwnerOnly,
        )?;
        atlas_core::fs::write_atomic(&cert, ca.pem().as_bytes(), atlas_core::fs::Mode::Default)?;
        Ok(Ca {
            cert_der: ca.der().clone(),
            issuer: Issuer::new(ca_params(), key_pair),
        })
    }

    fn from_pem(cert_pem: &str, key_pem: &str) -> std::io::Result<Self> {
        let key_pair = KeyPair::from_pem(key_pem).map_err(std::io::Error::other)?;
        let cert_der =
            CertificateDer::from_pem_slice(cert_pem.as_bytes()).map_err(std::io::Error::other)?;
        Ok(Ca {
            cert_der,
            issuer: Issuer::new(ca_params(), key_pair),
        })
    }

    /// A certificate for `host` (a `*.localhost` name), with the CA after it in the chain.
    pub fn issue(&self, host: &str) -> Result<CertifiedKey, String> {
        let key_pair = KeyPair::generate().map_err(|e| e.to_string())?;
        let mut params =
            CertificateParams::new(vec![host.to_string()]).map_err(|e| e.to_string())?;
        params.distinguished_name.push(DnType::CommonName, host);
        let now = SystemTime::now();
        params.not_before = (now - DAY).into();
        params.not_after = (now + DAY * LEAF_DAYS as u32).into();
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.use_authority_key_identifier_extension = true;
        let cert = params
            .signed_by(&key_pair, &self.issuer)
            .map_err(|e| e.to_string())?;
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key_pair.serialize_der()));
        let signing =
            rustls::crypto::ring::sign::any_supported_type(&key).map_err(|e| e.to_string())?;
        Ok(CertifiedKey::new(
            vec![cert.der().clone(), self.cert_der.clone()],
            signing,
        ))
    }
}

/// Picks the certificate for the name a client asks for (SNI), issuing it the first time. Issuance happens under one
/// lock, so 50 browsers tabs opening a name at once get one certificate. Names outside `*.localhost` get none (the CA
/// could not sign them anyway).
pub struct Resolver {
    ca: Ca,
    issued: Mutex<HashMap<String, Arc<CertifiedKey>>>,
}

impl std::fmt::Debug for Resolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Resolver").finish_non_exhaustive()
    }
}

impl Resolver {
    pub fn new(ca: Ca) -> Self {
        Resolver {
            ca,
            issued: Mutex::new(HashMap::new()),
        }
    }

    /// The certificate for `host`, issued now when it is the first ask.
    pub fn for_host(&self, host: &str) -> Option<Arc<CertifiedKey>> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        if host != "localhost" && !host.ends_with(".localhost") {
            return None;
        }
        let mut issued = self
            .issued
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(k) = issued.get(&host) {
            return Some(k.clone());
        }
        let key = Arc::new(self.ca.issue(&host).ok()?);
        issued.insert(host, key.clone());
        Some(key)
    }

    #[cfg(test)]
    pub(crate) fn issued_count(&self) -> usize {
        self.issued.lock().unwrap().len()
    }
}

impl ResolvesServerCert for Resolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.for_host(hello.server_name()?)
    }
}

/// The TLS setup the proxy serves with: SNI resolver, HTTP/2 offered first (ALPN), HTTP/1.1 after.
pub fn server_config(resolver: Arc<Resolver>) -> Arc<rustls::ServerConfig> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap_or_else(|_| unreachable!("ring supports the default protocol versions"))
        .with_no_client_auth()
        .with_cert_resolver(resolver);
    cfg.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    Arc::new(cfg)
}
