//! OpenSSH signatures (`ssh-keygen -Y sign`, the `sshsig` format), restricted to what Atlas uses: key type
//! `ssh-ed25519`, hash `sha512`. Verification sits on `ring` (already in the tree for TLS), so it adds no crate;
//! `ssh-keygen` is the oracle in the tests, and `ssh-keygen -Y verify` checks what [`sign`] makes.
//!
//! Two users: release signatures (`release_verify`, namespace `atlas-release`, keys of the maintainers) and the audit
//! of a crew server (`audit_chain`, namespaces `atlas-audit` and `atlas-audit-head`, the server's own key). A
//! signature is only valid in the namespace it was made for, so one kind cannot be replayed as the other.

use anyhow::{Result, bail};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use sha2::{Digest, Sha256, Sha512};
use thiserror::Error;

const KEY_TYPE: &[u8] = b"ssh-ed25519";
const MAGIC: &[u8] = b"SSHSIG";
pub(crate) const BEGIN: &str = "-----BEGIN SSH SIGNATURE-----";
pub(crate) const END: &str = "-----END SSH SIGNATURE-----";
/// The line width `ssh-keygen` armors a signature at.
const ARMOR_WIDTH: usize = 70;

#[derive(Debug, Error, PartialEq)]
pub enum SigError {
    #[error("malformed signature file ({0})")]
    Malformed(&'static str),
    #[error("signature was made for another namespace")]
    Namespace,
    #[error("signature hash is not sha512")]
    Hash,
    #[error("signature key is not an ssh-ed25519 key")]
    KeyType,
    #[error("not signed by a trusted key")]
    Untrusted,
    #[error("signature does not match the file")]
    Invalid,
    #[error("signing key {0} is not valid today (outside its valid-after/valid-before)")]
    Expired(String),
}

/// A length-prefixed SSH string off the front of `b`.
fn field<'a>(b: &mut &'a [u8]) -> Option<&'a [u8]> {
    let n = u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as usize;
    let f = b.get(4..)?.get(..n)?;
    *b = &b[4 + n..];
    Some(f)
}

fn put(out: &mut Vec<u8>, f: &[u8]) {
    out.extend((f.len() as u32).to_be_bytes());
    out.extend(f);
}

/// The 32 raw bytes of an `ssh-ed25519` key blob, or None for any other shape.
pub(crate) fn ed25519_key(blob: &[u8]) -> Option<&[u8]> {
    let mut b = blob;
    let (t, k) = (field(&mut b)?, field(&mut b)?);
    (t == KEY_TYPE && k.len() == 32 && b.is_empty()).then_some(k)
}

/// The SSH wire encoding of an ed25519 public key.
pub fn key_blob(public: &[u8; 32]) -> Vec<u8> {
    let mut b = Vec::with_capacity(51);
    put(&mut b, KEY_TYPE);
    put(&mut b, public);
    b
}

/// The blob of an OpenSSH public key line (`ssh-ed25519 AAAA… comment`).
pub fn blob_of_line(line: &str) -> Result<Vec<u8>> {
    let b64 = match line.split_whitespace().collect::<Vec<_>>()[..] {
        ["ssh-ed25519", b64, ..] => b64,
        _ => bail!("only ssh-ed25519 public keys are accepted"),
    };
    let blob = STANDARD.decode(b64)?;
    if ed25519_key(&blob).is_none() {
        bail!("not a well-formed ssh-ed25519 public key");
    }
    Ok(blob)
}

/// `ssh-ed25519 AAAA… comment`: the line `ssh-keygen` prints for the key.
pub fn public_line(public: &[u8; 32], comment: &str) -> String {
    format!(
        "ssh-ed25519 {} {comment}",
        STANDARD.encode(key_blob(public))
    )
}

/// `SHA256:…`, the OpenSSH fingerprint of a key blob.
pub fn fingerprint(blob: &[u8]) -> String {
    let d = Sha256::digest(blob);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(d)
    )
}

/// What a signature file holds, structurally valid and not yet checked against any key or file.
pub struct Parsed {
    /// The signer's public key, as the SSH wire blob.
    pub key_blob: Vec<u8>,
    ns: Vec<u8>,
    reserved: Vec<u8>,
    hash: Vec<u8>,
    sig_blob: Vec<u8>,
}

/// Read an armored `ssh-keygen -Y sign` file, for `namespace` only, with an ed25519 key and sha512.
pub fn parse(sig_pem: &str, namespace: &str) -> Result<Parsed, SigError> {
    use SigError::*;
    let lines: Vec<&str> = sig_pem.lines().map(str::trim).collect();
    let [first, body @ .., last] = lines.as_slice() else {
        return Err(Malformed("no armor"));
    };
    if *first != BEGIN || *last != END {
        return Err(Malformed("no armor"));
    }
    let raw = STANDARD
        .decode(body.concat())
        .map_err(|_| Malformed("not base64"))?;
    let mut r = raw.as_slice();
    if r.get(..MAGIC.len()) != Some(MAGIC)
        || r.get(MAGIC.len()..MAGIC.len() + 4) != Some(&[0, 0, 0, 1])
    {
        return Err(Malformed("not an sshsig v1"));
    }
    r = &r[MAGIC.len() + 4..];
    let (Some(pk_blob), Some(ns), Some(reserved), Some(hash), Some(sig_blob)) = (
        field(&mut r),
        field(&mut r),
        field(&mut r),
        field(&mut r),
        field(&mut r),
    ) else {
        return Err(Malformed("truncated"));
    };
    if !r.is_empty() {
        return Err(Malformed("trailing bytes"));
    }
    if ns != namespace.as_bytes() {
        return Err(Namespace);
    }
    if hash != b"sha512" {
        return Err(Hash);
    }
    ed25519_key(pk_blob).ok_or(KeyType)?;
    Ok(Parsed {
        key_blob: pk_blob.to_vec(),
        ns: ns.to_vec(),
        reserved: reserved.to_vec(),
        hash: hash.to_vec(),
        sig_blob: sig_blob.to_vec(),
    })
}

/// What ssh-keygen signs: magic, namespace, reserved, hash name, then the SHA-512 of the file.
fn signed_payload(ns: &[u8], reserved: &[u8], hash: &[u8], data: &[u8]) -> Vec<u8> {
    let mut signed = MAGIC.to_vec();
    for f in [ns, reserved, hash] {
        put(&mut signed, f);
    }
    put(&mut signed, &Sha512::digest(data));
    signed
}

impl Parsed {
    /// Whether the signature is valid over `data` for the key it names.
    pub fn verify(&self, data: &[u8]) -> Result<(), SigError> {
        let pk = ed25519_key(&self.key_blob).ok_or(SigError::KeyType)?;
        let mut sb = self.sig_blob.as_slice();
        let sig = match (field(&mut sb), field(&mut sb)) {
            (Some(KEY_TYPE), Some(sig)) if sb.is_empty() => sig,
            _ => return Err(SigError::Malformed("signature is not ssh-ed25519")),
        };
        UnparsedPublicKey::new(&ED25519, pk)
            .verify(
                &signed_payload(&self.ns, &self.reserved, &self.hash, data),
                sig,
            )
            .map_err(|_| SigError::Invalid)
    }
}

/// Verify `sig_pem` over `data` in `namespace` against one key (an OpenSSH public key line, or its blob).
pub fn verify_with(
    key_blob: &[u8],
    namespace: &str,
    data: &[u8],
    sig_pem: &str,
) -> Result<(), SigError> {
    let p = parse(sig_pem, namespace)?;
    if p.key_blob != key_blob {
        return Err(SigError::Untrusted);
    }
    p.verify(data)
}

/// An armored sshsig of `data` in `namespace`, made with the ed25519 key of `seed`: what
/// `ssh-keygen -Y sign -n <namespace>` writes, and what `ssh-keygen -Y verify` and [`parse`] accept.
pub fn sign(seed: &[u8; 32], namespace: &str, data: &[u8]) -> Result<String> {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|e| anyhow::anyhow!("signing key: {e}"))?;
    let public: [u8; 32] = pair.public_key().as_ref().try_into()?;
    let sig = pair.sign(&signed_payload(namespace.as_bytes(), b"", b"sha512", data));
    let mut sig_blob = Vec::new();
    put(&mut sig_blob, KEY_TYPE);
    put(&mut sig_blob, sig.as_ref());
    let mut raw = MAGIC.to_vec();
    raw.extend([0, 0, 0, 1]);
    put(&mut raw, &key_blob(&public));
    put(&mut raw, namespace.as_bytes());
    put(&mut raw, b"");
    put(&mut raw, b"sha512");
    put(&mut raw, &sig_blob);
    let b64 = STANDARD.encode(raw);
    let mut out = format!("{BEGIN}\n");
    for chunk in b64.as_bytes().chunks(ARMOR_WIDTH) {
        out.push_str(std::str::from_utf8(chunk)?);
        out.push('\n');
    }
    out.push_str(END);
    out.push('\n');
    Ok(out)
}

/// The public half of the key made from `seed`.
pub fn public_of(seed: &[u8; 32]) -> Result<[u8; 32]> {
    let pair = Ed25519KeyPair::from_seed_unchecked(seed)
        .map_err(|e| anyhow::anyhow!("signing key: {e}"))?;
    Ok(pair.public_key().as_ref().try_into()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    const NS: &str = "atlas-audit";
    const DATA: &[u8] = b"one line\nanother\n";

    fn ssh_keygen(args: &[&str]) {
        let o = Command::new("ssh-keygen")
            .args(args)
            .env_remove("SSH_AUTH_SOCK")
            .output()
            .expect("ssh-keygen is required by these tests (the signature oracle)");
        assert!(
            o.status.success(),
            "ssh-keygen {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }

    fn seed() -> [u8; 32] {
        let mut s = [0u8; 32];
        for (i, b) in s.iter_mut().enumerate() {
            *b = (i as u8).wrapping_mul(7).wrapping_add(3);
        }
        s
    }

    #[test]
    fn a_signature_made_here_verifies_with_ssh_keygen_and_one_made_by_ssh_keygen_verifies_here() {
        let dir = tempfile::tempdir().unwrap();
        let p = |n: &str| dir.path().join(n);
        let public = public_of(&seed()).unwrap();
        // Ours -> ssh-keygen.
        let sig = sign(&seed(), NS, DATA).unwrap();
        std::fs::write(p("sig"), &sig).unwrap();
        std::fs::write(p("data"), DATA).unwrap();
        std::fs::write(
            p("allowed"),
            format!(
                "atlas-crew namespaces=\"{NS}\" {}\n",
                public_line(&public, "")
            ),
        )
        .unwrap();
        let verify = |ns: &str, data: &std::path::Path| {
            Command::new("ssh-keygen")
                .args(["-Y", "verify", "-f"])
                .arg(p("allowed"))
                .args(["-I", "atlas-crew", "-n", ns, "-s"])
                .arg(p("sig"))
                .stdin(std::fs::File::open(data).unwrap())
                .env_remove("SSH_AUTH_SOCK")
                .output()
                .unwrap()
                .status
                .success()
        };
        assert!(verify(NS, &p("data")), "ssh-keygen rejects our signature");
        std::fs::write(p("other"), b"one line\nanother!\n").unwrap();
        assert!(!verify(NS, &p("other")));
        // ssh-keygen -> ours.
        ssh_keygen(&[
            "-q",
            "-N",
            "",
            "-t",
            "ed25519",
            "-f",
            p("k").to_str().unwrap(),
        ]);
        ssh_keygen(&[
            "-Y",
            "sign",
            "-n",
            NS,
            "-f",
            p("k").to_str().unwrap(),
            p("data").to_str().unwrap(),
        ]);
        let theirs = std::fs::read_to_string(p("data.sig")).unwrap();
        let blob = blob_of_line(&std::fs::read_to_string(p("k.pub")).unwrap()).unwrap();
        assert_eq!(verify_with(&blob, NS, DATA, &theirs), Ok(()));
        assert_eq!(
            verify_with(&blob, NS, b"x", &theirs),
            Err(SigError::Invalid)
        );
    }

    #[test]
    fn a_signature_is_valid_only_in_its_namespace() {
        let sig = sign(&seed(), NS, DATA).unwrap();
        let blob = key_blob(&public_of(&seed()).unwrap());
        assert_eq!(verify_with(&blob, NS, DATA, &sig), Ok(()));
        for other in ["atlas-audit-head", "atlas-release"] {
            assert_eq!(
                verify_with(&blob, other, DATA, &sig),
                Err(SigError::Namespace)
            );
        }
    }

    #[test]
    fn another_key_is_untrusted_and_the_fingerprint_is_openssh_s() {
        let sig = sign(&seed(), NS, DATA).unwrap();
        let mut s2 = seed();
        s2[0] ^= 1;
        let blob2 = key_blob(&public_of(&s2).unwrap());
        assert_eq!(
            verify_with(&blob2, NS, DATA, &sig),
            Err(SigError::Untrusted)
        );
        let dir = tempfile::tempdir().unwrap();
        let k = dir.path().join("k");
        ssh_keygen(&["-q", "-N", "", "-t", "ed25519", "-f", k.to_str().unwrap()]);
        let out = Command::new("ssh-keygen")
            .args(["-l", "-f", k.with_extension("pub").to_str().unwrap()])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let blob =
            blob_of_line(&std::fs::read_to_string(k.with_extension("pub")).unwrap()).unwrap();
        assert!(
            text.contains(&fingerprint(&blob)),
            "{text} vs {}",
            fingerprint(&blob)
        );
    }
}
