//! Signed library writes (`docs/protocol.md`, "Signed writes").
//!
//! Each node signs the library writes it makes with its TLS key (ECDSA
//! P-256, `crate::tls`), and every node checks a write's signature
//! against the certificate the membership pins for its writer
//! (`crate::members`), whoever relays it. A member relaying writes can
//! then pass them on, but not make one up in another member's name.
//!
//! **What is signed** ([`message`]): the canonical encoding of the
//! library id, the writer's vault id, its sequence number, the
//! document's kind and key, the write's time on its writer's hybrid
//! logical clock (`at` and `lc`, which order the writes) and the hash of its
//! content ([`content_hash`]: the value, the write it replaced, `base`,
//! and an album's `members`). The encoding is a JSON array of those, in
//! that order, behind the tag [`TAG`]; the content is hashed as
//! canonical JSON ([`canonical`]: object keys sorted, no spaces).
//!
//! **The signature** is the change's `sig` field: the ECDSA P-256 SHA-256
//! signature (ASN.1 DER), as lowercase hex. The certificates travel beside
//! the changes, once per writer in each exchange message
//! (`certificates`, by vault id, the DER as hex); a receiver takes one
//! only when its fingerprint is the one the membership pins.

use std::sync::Arc;

use rustls::SignatureScheme;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::sign::SigningKey;
use serde_json::{Value, json};
use sha2::Digest;

/// The tag that starts every signed message: the format's version.
pub const TAG: &str = "helios-write/1";

/// The refusal code of a write whose signature is missing or wrong.
pub const CODE: &str = "signature";

/// `value` as canonical JSON: object keys sorted, no whitespace, every
/// scalar as `serde_json` writes it.
pub fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.into_iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(k.clone()).to_string());
                out.push(':');
                write_canonical(&map[k], out);
            }
            out.push('}');
        }
        Value::Array(list) => {
            out.push('[');
            for (i, v) in list.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(v, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// `bytes` as lowercase hex.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The bytes `text` (lowercase or uppercase hex) holds.
pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

/// The SHA-256, as hex, of a change's content: its `value`, `base` and
/// `members`, each null when absent, as canonical JSON.
pub fn content_hash(change: &Value) -> String {
    let content = json!({
        "value": change["value"],
        "base": change["base"],
        "members": change["members"],
    });
    hex(&sha2::Sha256::digest(canonical(&content).as_bytes()))
}

/// The bytes a write's signature covers: `[TAG, library, writer, seq,
/// kind, key, at, lc, content hash]` as compact JSON. `lc` is covered
/// with `at`: the two order the writes, so a relay cannot reorder one.
pub fn message(library: &str, change: &Value) -> Vec<u8> {
    json!([
        TAG,
        library,
        change["writer"].as_str().unwrap_or_default(),
        change["seq"].as_u64().unwrap_or(0),
        change["kind"].as_str().unwrap_or_default(),
        change["key"].as_str().unwrap_or_default(),
        change["at"].as_u64().unwrap_or(0),
        change["lc"].as_u64().unwrap_or(0),
        content_hash(change),
    ])
    .to_string()
    .into_bytes()
}

/// Signs this node's writes with its TLS key.
#[derive(Clone)]
pub struct Signer {
    key: Arc<dyn SigningKey>,
    /// This node's certificate, the DER as hex.
    pub certificate: String,
}

impl std::fmt::Debug for Signer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Signer").finish_non_exhaustive()
    }
}

impl Signer {
    /// The signer of a certificate and its PKCS #8 key.
    ///
    /// # Errors
    /// The key is not an ECDSA key rustls can sign with.
    pub fn new(cert: &crate::tls::NodeCertificate) -> Result<Self, String> {
        let der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key.clone()));
        let key = rustls::crypto::ring::sign::any_ecdsa_type(&der)
            .map_err(|e| format!("the node's TLS key cannot sign: {e}"))?;
        Ok(Self {
            key,
            certificate: hex(&cert.der),
        })
    }

    /// The signer of `vault`'s certificate (minted the first time).
    ///
    /// # Errors
    /// The vault's, or the key cannot sign.
    pub fn of<S: helios_vault::Store>(vault: &helios_vault::Vault<S>) -> Result<Self, String> {
        Self::new(&crate::tls::certificate(vault)?)
    }

    /// Signs `change`, a write of library `library`: its `sig` set.
    ///
    /// # Errors
    /// The key refused to sign.
    pub fn sign(&self, library: &str, change: &mut Value) -> Result<(), String> {
        let signer = self
            .key
            .choose_scheme(&[SignatureScheme::ECDSA_NISTP256_SHA256])
            .ok_or("the node's TLS key is not an ECDSA P-256 key")?;
        let sig = signer
            .sign(&message(library, change))
            .map_err(|e| format!("signing a write: {e}"))?;
        if let Some(map) = change.as_object_mut() {
            map.remove("sig");
        }
        change["sig"] = json!(hex(&sig));
        Ok(())
    }
}

/// Checks `change`'s signature, in library `library`, against the
/// certificate `certificate` (its DER).
///
/// # Errors
/// The reason, for a refusal with `code: signature`.
pub fn verify(library: &str, change: &Value, certificate: &[u8]) -> Result<(), String> {
    let writer = change["writer"].as_str().unwrap_or("?");
    let seq = change["seq"].as_u64().unwrap_or(0);
    let Some(sig) = change["sig"].as_str() else {
        return Err(format!("write {seq} of {writer} is not signed"));
    };
    let Some(sig) = unhex(sig) else {
        return Err(format!("write {seq} of {writer} has a damaged signature"));
    };
    let der = CertificateDer::from(certificate);
    let cert = webpki::EndEntityCert::try_from(&der)
        .map_err(|e| format!("the certificate of {writer} cannot be read: {e}"))?;
    cert.verify_signature(
        webpki::ring::ECDSA_P256_SHA256,
        &message(library, change),
        &sig,
    )
    .map_err(|_| {
        format!(
            "write {seq} of {writer} does not match its signature: it was not written so by \
             {writer}"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change() -> Value {
        json!({
            "kind": "node", "key": "v-a", "writer": "v-a", "seq": 7, "at": 1_000,
            "value": { "placement": "preferred", "b": [1, 2] }, "base": null,
        })
    }

    #[test]
    fn the_canonical_encoding_is_stable() {
        // Key order does not change it; the bytes are pinned so a change
        // of the format is a deliberate one (and a new tag).
        let a = json!({ "b": 1, "a": { "y": [true, null], "x": "é\n" } });
        let b: Value = serde_json::from_str(r#"{"a":{"x":"é\n","y":[true,null]},"b":1}"#).unwrap();
        assert_eq!(canonical(&a), canonical(&b));
        assert_eq!(canonical(&a), r#"{"a":{"x":"é\n","y":[true,null]},"b":1}"#);
        let message = String::from_utf8(message("lib-1", &change())).unwrap();
        assert_eq!(
            message,
            format!(
                r#"["helios-write/1","lib-1","v-a",7,"node","v-a",1000,0,"{}"]"#,
                content_hash(&change())
            )
        );
        assert_eq!(
            content_hash(&change()),
            hex(&sha2::Sha256::digest(
                br#"{"base":null,"members":null,"value":{"b":[1,2],"placement":"preferred"}}"#
            ))
        );
        // A missing base and a null one are the same content.
        let mut no_base = change();
        no_base.as_object_mut().unwrap().remove("base");
        assert_eq!(content_hash(&no_base), content_hash(&change()));
    }

    #[test]
    fn a_signed_write_verifies_and_a_tampered_one_does_not() {
        let doc = crate::tls::mint().unwrap();
        let cert = crate::tls::NodeCertificate {
            der: unhex(doc["certificate"].as_str().unwrap()).unwrap(),
            key: unhex(doc["key"].as_str().unwrap()).unwrap(),
            fingerprint: String::new(),
        };
        let signer = Signer::new(&cert).unwrap();
        let mut write = change();
        signer.sign("lib-1", &mut write).unwrap();
        verify("lib-1", &write, &cert.der).unwrap();
        // Another library, value, seq, key or time (`at` or `lc`): refused.
        assert!(verify("lib-2", &write, &cert.der).is_err());
        for (field, to) in [
            ("value", json!(1)),
            ("seq", json!(8)),
            ("key", json!("v-b")),
            ("at", json!(1_001)),
            ("lc", json!(1)),
            ("base", json!({ "writer": "v-b", "seq": 1 })),
        ] {
            let mut tampered = write.clone();
            tampered[field] = to;
            assert!(verify("lib-1", &tampered, &cert.der).is_err(), "{field}");
        }
        // Another node's certificate: refused.
        let other = crate::tls::mint().unwrap();
        let other = unhex(other["certificate"].as_str().unwrap()).unwrap();
        assert!(verify("lib-1", &write, &other).is_err());
        // No signature: refused.
        let mut bare = write.clone();
        bare.as_object_mut().unwrap().remove("sig");
        assert!(verify("lib-1", &bare, &cert.der).is_err());
    }
}
