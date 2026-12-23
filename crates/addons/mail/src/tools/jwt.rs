//! Port of `odoo/addons/mail/tools/jwt.py` (unit mail-tls-web_push, which also
//! owns `web_push.rs` — the Python file imports this module).
//!
//! ES256 / HS256 JSON Web Tokens (RFC 7519) and the VAPID key pair (RFC 8292)
//! used by the web push notifications.
//!
//! Mappings: `base64`/`binascii` → the `base64` crate (a padding-indifferent
//! URL-safe engine stands in for `urlsafe_b64decode(value + "==")`),
//! `hashlib`/`hmac` → `sha2` + `hmac`, the `cryptography` ECDSA over P-256 →
//! `p256::ecdsa`. Python raises bare `ValueError`s for every malformed token;
//! the port returns `OdooError::internal` with the same messages.

use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use odoo::prelude::*;
use p256::ecdsa::signature::{Signer, Verifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use p256::elliptic_curve::sec1::ToEncodedPoint as _;
use p256::SecretKey;
use rand::RngCore;
use sha2::Sha256;

// ------------------------------------------------------------
// Errors specific to JWT
// ------------------------------------------------------------

/// `InvalidVapidError(Exception)`: the service worker's VAPID public key does
/// not match the one stored in the database. Python catches it by type; the
/// ported callers match on [`InvalidVapidError::matches`] (the message is the
/// one the only raise, `mail_push_device.py`, uses).
pub struct InvalidVapidError;

impl InvalidVapidError {
    /// The message of the only `raise InvalidVapidError(...)` in the codebase.
    pub const MESSAGE: &'static str = "Invalid VAPID public key";

    /// `raise InvalidVapidError(message)`.
    pub fn error(message: impl Into<String>) -> OdooError {
        OdooError::internal(message)
    }

    /// `except InvalidVapidError:`.
    pub fn matches(e: &OdooError) -> bool {
        matches!(e, OdooError::Internal(m) if m == Self::MESSAGE)
    }
}

// ------------------------------------------------------------
// JWT
// ------------------------------------------------------------

/// `Algorithm(enum.Enum)`: the JWT signing algorithms this module supports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    /// `ES256 = "ES256"`: ECDSA SHA-256.
    Es256,
    /// `HS256 = "HS256"`: HMAC SHA-256.
    Hs256,
}

impl Algorithm {
    /// The `enum.Enum` value.
    pub fn value(self) -> &'static str {
        match self {
            Algorithm::Es256 => "ES256",
            Algorithm::Hs256 => "HS256",
        }
    }
}

impl std::fmt::Display for Algorithm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.value())
    }
}

/// `base64.urlsafe_b64decode(value + "==")`: the Python decoder tolerates a
/// missing padding, so the engine here accepts both padded and unpadded input.
static URL_SAFE_INDIFFERENT: LazyLock<GeneralPurpose> = LazyLock::new(|| {
    GeneralPurpose::new(
        &base64::alphabet::URL_SAFE,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    )
});

/// `time.time()`.
fn time_time() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// `_generate_keys(key_encoding, key_format)`: a fresh P-256 key pair — the
/// private scalar as 32 big-endian bytes and the public key X9.62-encoded
/// uncompressed (`0x04 | x | y`, 65 bytes). The Python parameters only choose
/// the serialization of the public key; both call sites use the X9.62 /
/// uncompressed one, so the port hardcodes it and drops the parameters.
///
/// `ec.generate_private_key(ec.SECP256R1(), default_backend())`: the random
/// scalar comes from `rand` (p256 is built without its `rand_core` feature).
fn _generate_keys() -> OdooResult<(Vec<u8>, Vec<u8>)> {
    let mut scalar = [0u8; 32];
    rand::rng().fill_bytes(&mut scalar);
    let private_object = SecretKey::from_slice(&scalar)
        .map_err(|_| OdooError::internal("could not generate a P-256 private key"))?;
    let private_bytes = private_object.to_bytes().to_vec();
    let public_bytes = private_object.public_key().to_encoded_point(false);
    Ok((private_bytes, public_bytes.as_bytes().to_vec()))
}

/// `generate_vapid_keys()`: generate the VAPID (Voluntary Application Server
/// Identification) used for the Web Push. This function generates a signing
/// key pair usable with the Elliptic Curve Digital Signature Algorithm (ECDSA)
/// over the P-256 curve. https://www.rfc-editor.org/rfc/rfc8292
///
/// Returns the tuple `(private_key, public_key)`, both unpadded base64url.
pub fn generate_vapid_keys() -> OdooResult<(String, String)> {
    let (private, public) = _generate_keys()?;
    let private_string = URL_SAFE_NO_PAD.encode(private);
    let public_string = URL_SAFE_NO_PAD.encode(public);
    Ok((private_string, public_string))
}

/// `base64_decode_with_padding(value)`: URL-safe base64 decoding that works
/// with or without the `=` padding (the Python appends `==` before decoding).
pub fn base64_decode_with_padding(value: &str) -> OdooResult<Vec<u8>> {
    URL_SAFE_INDIFFERENT
        .decode(value)
        .map_err(|e| OdooError::internal(format!("invalid base64: {e}")))
}

/// `_generate_jwt(claims, key, algorithm)`: build and sign the token —
/// `base64url(header).base64url(payload).base64url(signature)`.
fn _generate_jwt(claims: &Object, key: &str, algorithm: Algorithm) -> OdooResult<String> {
    // json.dumps keeps the key order of the dict (`typ` then `alg`), like the
    // preserve_order `serde_json` used here. The bytes are compact (`{"a":1}`
    // instead of Python's `{"a": 1}`) — a JWT consumer parses the JSON, so the
    // spacing is irrelevant as long as sign and verify agree.
    let header = serde_json::to_string(&v!({
        "typ": "JWT",
        "alg": algorithm.value(),
    }))
    .map_err(|e| OdooError::internal(format!("could not serialize the JOSE header: {e}")))?;
    let jose_header = URL_SAFE_NO_PAD.encode(header);
    let payload = URL_SAFE_NO_PAD.encode(
        serde_json::to_string(&Value::Object(claims.clone()))
            .map_err(|e| OdooError::internal(format!("could not serialize the claims: {e}")))?,
    );
    let unsigned_token = format!("{jose_header}.{payload}");
    let key_decoded = base64_decode_with_padding(key)?;

    // `utils.decode_dss_signature(signature)` then `r.to_bytes(32) + s.to_bytes(32)`:
    // the p256 fixed-size signature is already the 64-byte big-endian `r || s`.
    let sig = match algorithm {
        Algorithm::Hs256 => {
            let mut mac = Hmac::<Sha256>::new_from_slice(&key_decoded)
                .map_err(|e| OdooError::internal(format!("invalid HMAC key: {e}")))?;
            mac.update(unsigned_token.as_bytes());
            URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
        }
        Algorithm::Es256 => {
            // Retrieve the private key using a P256 elliptic curve
            let private_key = SigningKey::try_from(key_decoded.as_slice())
                .map_err(|_| OdooError::internal("Invalid signature"))?;
            let signature: Signature = private_key.sign(unsigned_token.as_bytes());
            URL_SAFE_NO_PAD.encode(signature.to_bytes())
        }
    };

    Ok(format!("{unsigned_token}.{sig}"))
}

/// `sign(claims, key, ttl, algorithm)`: a JSON Web Token is a signed pair of
/// JSON objects, turned into base64 strings.
///
/// RFC: https://www.rfc-editor.org/rfc/rfc7519
///
/// * `claims`: the payload of the jwt: https://www.rfc-editor.org/rfc/rfc7519#section-4.1
/// * `key`: base64 string
/// * `ttl`: the time to live of the token in seconds ('exp' claim)
/// * `algorithm`: to use to sign the token
///
/// Returns the JSON Web Token. The `exp` claim is added to `claims`, like the
/// Python which mutates the dict in place.
pub fn sign(claims: &mut Object, key: &str, ttl: i64, algorithm: Algorithm) -> OdooResult<String> {
    let non_padded_key = key.trim_end_matches('=');
    // `assert ttl` (no message in the Python)
    if ttl == 0 {
        return Err(OdooError::internal("ttl"));
    }
    claims.insert("exp".to_string(), Value::Int(time_time() as i64 + ttl));
    _generate_jwt(claims, non_padded_key, algorithm)
}

/// `verify(token, key, algorithm)`: verify a JSON Web Token and its optional
/// expiration claim.
///
/// * `token`: the token to verify
/// * `key`: the key to use to verify the token
/// * `algorithm`: the algorithm to use to verify the token
///
/// Errors with the Python `ValueError` messages if the token has invalid JSON
/// objects, an unexpected algorithm, an invalid signature or an invalid or
/// elapsed expiration. Returns the payload of the token (claims).
pub fn verify(token: &str, key: &str, algorithm: Algorithm) -> OdooResult<Object> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        let error = "Invalid token format";
        return Err(OdooError::internal(error));
    }
    let (header_part, payload_part, signature_part) = (parts[0], parts[1], parts[2]);
    let header = json_object(&base64_decode_with_padding(header_part)?)?;
    let payload = json_object(&base64_decode_with_padding(payload_part)?)?;
    if !matches!(&header, Value::Object(_)) || !matches!(&payload, Value::Object(_)) {
        let error = "Invalid token format: header and payload must be JSON objects";
        return Err(OdooError::internal(error));
    }
    let header = header.as_object().expect("checked above");
    let payload = payload.as_object().expect("checked above");
    if header.get("alg").and_then(Value::as_str) != Some(algorithm.value()) {
        return Err(OdooError::internal(format!(
            "Invalid algorithm. Expected {}, got {}",
            algorithm.value(),
            header.get("alg").map_or("None".to_string(), |v| v.to_string()),
        )));
    }
    let unsigned_token = format!("{header_part}.{payload_part}");
    let key_decoded = base64_decode_with_padding(key)?;
    let signature_decoded = base64_decode_with_padding(signature_part)?;
    match algorithm {
        Algorithm::Hs256 => {
            let mut mac = Hmac::<Sha256>::new_from_slice(&key_decoded)
                .map_err(|e| OdooError::internal(format!("invalid HMAC key: {e}")))?;
            mac.update(unsigned_token.as_bytes());
            // `hmac.compare_digest(expected_signature, signature_decoded)`
            if mac.verify_slice(&signature_decoded).is_err() {
                let error = "Invalid signature";
                return Err(OdooError::internal(error));
            }
        }
        Algorithm::Es256 => {
            if signature_decoded.len() != 64 {
                let error = "Invalid signature length";
                return Err(OdooError::internal(error));
            }
            // The Python `try/except (ValueError, InvalidSignature)` maps both
            // a bad point encoding and a bad signature to the same error.
            let invalid_signature = || OdooError::internal("Invalid signature");
            let public_key =
                VerifyingKey::from_sec1_bytes(&key_decoded).map_err(|_| invalid_signature())?;
            let signature = Signature::from_slice(&signature_decoded)
                .map_err(|_| invalid_signature())?;
            if public_key.verify(unsigned_token.as_bytes(), &signature).is_err() {
                return Err(invalid_signature());
            }
        }
    }
    if let Some(expiration) = payload.get("exp") {
        // bool is an `int` subclass in Python but the check rejects it first.
        let expiration = match expiration {
            Value::Bool(_) => return Err(OdooError::internal("Invalid expiration")),
            Value::Int(i) => *i as f64,
            Value::Float(f) if f.is_finite() => *f,
            _ => return Err(OdooError::internal("Invalid expiration")),
        };
        if expiration <= time_time() {
            let error = "Token expired";
            return Err(OdooError::internal(error));
        }
    }
    Ok(payload.clone())
}

/// `json.loads(..)`: parse the decoded token part; the Python lets the
/// `json.JSONDecodeError` (a `ValueError`) propagate with its own message.
fn json_object(bytes: &[u8]) -> OdooResult<Value> {
    let text = String::from_utf8(bytes.to_vec())
        .map_err(|e| OdooError::internal(format!("invalid UTF-8 in token part: {e}")))?;
    serde_json::from_str(&text)
        .map(Value::from_json)
        .map_err(|e| OdooError::internal(format!("invalid JSON in token part: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `{aud, sub}` claims like `push_to_end_point` builds.
    fn sample_claims() -> Object {
        vals!({
            "aud": "https://updates.push.services.mozilla.com",
            "sub": "https://www.odoo.com",
        })
    }

    /// The generated pair is unpadded base64url and the public key is an
    /// uncompressed point (65 bytes starting with 0x04).
    #[test]
    fn generate_vapid_keys_shapes() {
        let (private, public) = generate_vapid_keys().unwrap();
        assert!(!private.contains('=') && !public.contains('='));
        assert!(!private.contains('+') && !private.contains('/'));
        let public_bytes = base64_decode_with_padding(&public).unwrap();
        assert_eq!(public_bytes.len(), 65);
        assert_eq!(public_bytes[0], 0x04);
        assert_eq!(base64_decode_with_padding(&private).unwrap().len(), 32);
    }

    /// `base64_decode_with_padding` accepts padded and unpadded input.
    #[test]
    fn base64_decode_with_padding_round_trip() {
        let encoded = URL_SAFE_NO_PAD.encode(b"Hello World");
        assert_eq!(base64_decode_with_padding(&encoded).unwrap(), b"Hello World");
        let padded = base64::engine::general_purpose::URL_SAFE.encode(b"Hello World");
        assert_eq!(base64_decode_with_padding(&padded).unwrap(), b"Hello World");
        assert!(base64_decode_with_padding("!!").is_err());
    }

    /// sign + verify round trip with the ES256 VAPID key pair.
    #[test]
    fn sign_and_verify_es256() {
        let (private, public) = generate_vapid_keys().unwrap();
        let mut claims = sample_claims();
        let token = sign(&mut claims, &private, 3600, Algorithm::Es256).unwrap();
        assert_eq!(token.split('.').count(), 3);
        let payload = verify(&token, &public, Algorithm::Es256).unwrap();
        assert_eq!(payload.get("aud").and_then(Value::as_str), Some("https://updates.push.services.mozilla.com"));
        assert_eq!(payload.get("sub").and_then(Value::as_str), Some("https://www.odoo.com"));
        assert!(payload.get("exp").and_then(Value::as_i64).unwrap_or(0) as f64 > time_time() - 10.0);
    }

    /// sign + verify round trip with HS256 and a shared secret.
    #[test]
    fn sign_and_verify_hs256() {
        let key = URL_SAFE_NO_PAD.encode(b"secret key of the test");
        let mut claims = sample_claims();
        let token = sign(&mut claims, &key, 3600, Algorithm::Hs256).unwrap();
        let payload = verify(&token, &key, Algorithm::Hs256).unwrap();
        assert_eq!(payload.get("sub").and_then(Value::as_str), Some("https://www.odoo.com"));
    }

    /// A tampered payload or signature fails with "Invalid signature".
    #[test]
    fn verify_rejects_tampered_tokens() {
        let (private, public) = generate_vapid_keys().unwrap();
        let mut claims = sample_claims();
        let token = sign(&mut claims, &private, 3600, Algorithm::Es256).unwrap();
        let parts: Vec<&str> = token.split('.').collect();

        // tamper the payload (a different valid JSON object)
        let payload = URL_SAFE_NO_PAD.encode(r#"{"aud": "evil", "sub": "evil"}"#);
        let tampered = format!("{}.{}.{}", parts[0], payload, parts[2]);
        assert_eq!(
            verify(&tampered, &public, Algorithm::Es256).unwrap_err().to_string(),
            "Invalid signature",
        );

        // tamper the signature
        let mut sig = base64_decode_with_padding(parts[2]).unwrap();
        sig[0] ^= 0xff;
        let tampered = format!("{}.{}.{}", parts[0], parts[1], URL_SAFE_NO_PAD.encode(sig));
        assert_eq!(
            verify(&tampered, &public, Algorithm::Es256).unwrap_err().to_string(),
            "Invalid signature",
        );

        // HS256, wrong key
        let key = URL_SAFE_NO_PAD.encode(b"secret key of the test");
        let token = sign(&mut sample_claims(), &key, 3600, Algorithm::Hs256).unwrap();
        let other_key = URL_SAFE_NO_PAD.encode(b"another secret");
        assert_eq!(
            verify(&token, &other_key, Algorithm::Hs256).unwrap_err().to_string(),
            "Invalid signature",
        );
    }

    /// An elapsed `exp` fails with "Token expired"; a negative ttl signs an
    /// already expired token (the Python `assert ttl` only rejects 0).
    #[test]
    fn verify_rejects_expired_tokens() {
        let (private, public) = generate_vapid_keys().unwrap();
        let token = sign(&mut sample_claims(), &private, -1, Algorithm::Es256).unwrap();
        assert_eq!(
            verify(&token, &public, Algorithm::Es256).unwrap_err().to_string(),
            "Token expired",
        );
    }

    /// Malformed tokens fail with the Python messages.
    #[test]
    fn verify_rejects_malformed_tokens() {
        let (private, public) = generate_vapid_keys().unwrap();
        let mut claims = sample_claims();
        let token = sign(&mut claims, &private, 3600, Algorithm::Es256).unwrap();

        assert_eq!(verify("a.b", &public, Algorithm::Es256).unwrap_err().to_string(), "Invalid token format");

        // a token signed with another algorithm fails the alg check
        let key = URL_SAFE_NO_PAD.encode(b"secret key of the test");
        let hs_token = sign(&mut sample_claims(), &key, 3600, Algorithm::Hs256).unwrap();
        let error = verify(&hs_token, &public, Algorithm::Es256).unwrap_err().to_string();
        assert!(error.starts_with("Invalid algorithm. Expected ES256, got HS256"), "{error}");

        // a wrong signature length
        let parts: Vec<&str> = token.split('.').collect();
        let short = format!("{}.{}.{}", parts[0], parts[1], URL_SAFE_NO_PAD.encode([0u8; 32]));
        assert_eq!(
            verify(&short, &public, Algorithm::Es256).unwrap_err().to_string(),
            "Invalid signature length",
        );

        // a non-object payload
        let header = URL_SAFE_NO_PAD.encode(r#"{"typ": "JWT", "alg": "ES256"}"#);
        let body = URL_SAFE_NO_PAD.encode("[1, 2]");
        let sig = parts[2];
        let bad = format!("{header}.{body}.{sig}");
        assert_eq!(
            verify(&bad, &public, Algorithm::Es256).unwrap_err().to_string(),
            "Invalid token format: header and payload must be JSON objects",
        );
    }
}
