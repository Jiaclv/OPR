//! Port of `odoo/addons/mail/tools/web_push.py` (unit mail-tls-web_push,
//! which also owns `jwt.rs` — the Python file does `from . import jwt`).
//!
//! Web Push message encryption (RFC 8291: ECDH over P-256 + HKDF + AES-GCM)
//! and the VAPID-authenticated POST of the encrypted payload (RFC 8292).
//!
//! Mappings: `cryptography` (P-256 ECDH, HKDF-SHA256, AESGCM, key
//! serialization) → `p256` + `hkdf` + `aes-gcm`; `os.urandom` → `rand`;
//! `requests` → `reqwest` (async, like the rest of the port —
//! `push_to_end_point` is `async fn`); `urllib.parse.urlsplit` → the `url`
//! crate; `textwrap.shorten` is reimplemented below (docstring of textwrap).
//! Python raises `DeviceUnreachableError` to flag an invalid subscription; the
//! port returns `OdooError::internal` and callers match on
//! [`DeviceUnreachableError::matches`].

use std::time::Duration;

use aes_gcm::aead::Aead;
use aes_gcm::{Aes128Gcm, KeyInit, Nonce};
use hkdf::Hkdf;
use odoo::prelude::*;
use p256::ecdh::diffie_hellman;
use p256::elliptic_curve::sec1::ToEncodedPoint as _;
use p256::PublicKey;
use rand::RngCore;
use sha2::Sha256;

/// `_logger = logging.getLogger(__name__)`
const _LOGGER_NAME: &str = "odoo.addons.mail.tools.web_push";

pub const MAX_PAYLOAD_SIZE: usize = 4096;

// size of the overhead of the header for all encryption blocks
// +-----------+-----------------+---------------------------+------------------------+
// | salt (16) | record_size (4) | sender_public_key.len (1) | sender_public_key (65) |
// +-----------+-----------------+---------------------------+------------------------+
// sender_public_key = 0x04 (1 byte) | X-coord (32 bytes) | Y-coord (32 bytes)
// using SECP256R1 curve + X9.62 encoding + SEC1 uncompressed formatting
pub const ENCRYPTION_HEADER_SIZE: usize = 16 + 4 + 1 + (1 + 32 + 32);

// size of the overhead of encryption per encryption block
// 1 padding delimiter (continue or final block) + 16-bytes in-message authentication tag from AEAD_AES_128_GCM
pub const ENCRYPTION_BLOCK_OVERHEAD: usize = 1 + 16;

/// `PUSH_NOTIFICATION_TYPE`: the notification types of the discuss calls.
#[allow(non_camel_case_types)]
pub struct PUSH_NOTIFICATION_TYPE;

impl PUSH_NOTIFICATION_TYPE {
    pub const CALL: &'static str = "CALL";
    pub const CANCEL: &'static str = "CANCEL";
}

/// `PUSH_NOTIFICATION_ACTION`: the answers of the discuss calls.
#[allow(non_camel_case_types)]
pub struct PUSH_NOTIFICATION_ACTION;

impl PUSH_NOTIFICATION_ACTION {
    pub const ACCEPT: &'static str = "ACCEPT";
    pub const DECLINE: &'static str = "DECLINE";
}

// ------------------------------------------------------------
// Errors specific to web push
// ------------------------------------------------------------

/// `DeviceUnreachableError(Exception)`: the push endpoint rejected the
/// notification (404/410 — the subscription is invalid) or the endpoint is
/// sure to be invalid. Python catches it by type; the ported callers match on
/// [`DeviceUnreachableError::matches`].
pub struct DeviceUnreachableError;

impl DeviceUnreachableError {
    /// The message the Python raises with.
    pub const MESSAGE: &'static str = "Device Unreachable";

    /// `raise DeviceUnreachableError(message)`.
    pub fn error(message: impl Into<String>) -> OdooError {
        OdooError::internal(message)
    }

    /// `except DeviceUnreachableError:`.
    pub fn matches(e: &OdooError) -> bool {
        matches!(e, OdooError::Internal(m) if m == Self::MESSAGE)
    }
}

// ------------------------------------------------------------
// Web Push
// ------------------------------------------------------------

/// `_iv(base, counter)`: the AES-GCM nonce of a record — the first 4 bytes of
/// `base` plus the counter XORed into the next 8. (Unused by the Python
/// module, kept for the correspondence.)
pub fn _iv(base: &[u8], counter: u64) -> Vec<u8> {
    let mut iv = base[..4].to_vec();
    let mask = u64::from_be_bytes(base[4..12].try_into().expect("8 bytes of base"));
    iv.extend_from_slice(&(counter ^ mask).to_be_bytes());
    iv
}

/// `_derive_key(salt, private_key, device)`: the AES-GCM content-encryption
/// key (16 bytes) and nonce base (12 bytes) of RFC 8291 section 3 — ECDH
/// between the ephemeral `private_key` and the browser's `p256dh` key, then
/// HKDF-SHA256 through the `auth` secret. `device` is the web push user
/// browser information (`{"endpoint": .., "keys": json}`).
pub fn _derive_key(salt: &[u8], private_key: &p256::SecretKey, device: &Object) -> OdooResult<([u8; 16], [u8; 12])> {
    // browser keys
    let keys = device
        .get("keys")
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the device has no keys"))?;
    let device_keys: Value = serde_json::from_str(keys)
        .map_err(|e| OdooError::internal(format!("invalid device keys: {e}")))?;
    let device_keys = device_keys
        .as_object()
        .ok_or_else(|| OdooError::internal("the device keys are not a JSON object"))?;
    let p256dh = crate::tools::jwt::base64_decode_with_padding(
        device_keys.get("p256dh").and_then(Value::as_str).unwrap_or_default(),
    )?;
    let auth = crate::tools::jwt::base64_decode_with_padding(
        device_keys.get("auth").and_then(Value::as_str).unwrap_or_default(),
    )?;

    // generate a public key derived from the browser public key
    let pub_key = PublicKey::from_sec1_bytes(&p256dh)
        .map_err(|_| OdooError::internal("invalid browser p256dh key"))?;
    let sender_pub_key = private_key.public_key().to_encoded_point(false);

    let context = [b"WebPush: info\x00".as_slice(), &p256dh, sender_pub_key.as_bytes()].concat();
    let key_info = b"Content-Encoding: aes128gcm\x00";
    let nonce_info = b"Content-Encoding: nonce\x00";

    // Create the 3 HKDF keys needed to encrypt the message (auth, key, nonce)
    let shared_secret = diffie_hellman(&private_key.to_nonzero_scalar(), pub_key.as_affine());
    let ikm = shared_secret.raw_secret_bytes();
    let hkdf_auth = Hkdf::<Sha256>::new(Some(auth.as_slice()), &ikm);
    let mut secret = [0u8; 32];
    hkdf_auth.expand(&context, &mut secret).map_err(invalid_length)?;
    // the key and nonce are HKDF'd through the auth secret (`hkdf_key.derive(secret)`)
    let hkdf_key = Hkdf::<Sha256>::new(Some(salt), &secret);
    let hkdf_nonce = Hkdf::<Sha256>::new(Some(salt), &secret);
    let mut key = [0u8; 16];
    let mut nonce = [0u8; 12];
    hkdf_key.expand(key_info, &mut key).map_err(invalid_length)?;
    hkdf_nonce.expand(nonce_info, &mut nonce).map_err(invalid_length)?;
    Ok((key, nonce))
}

/// The only failure of a fixed-size `Hkdf::expand` is a too long output, which
/// the constant lengths here cannot trigger.
fn invalid_length(e: hkdf::InvalidLength) -> OdooError {
    OdooError::internal(format!("HKDF output too long: {e}"))
}

/// `_encrypt_payload(content, device, record_size=MAX_PAYLOAD_SIZE)`: encrypt
/// a payload for Push Notification Endpoint using AES128GCM.
///
/// https://www.rfc-editor.org/rfc/rfc7516
/// https://www.rfc-editor.org/rfc/rfc8188
///
/// * `content`: the unencrypted payload
/// * `device`: the web push user browser information
/// * `record_size`: record size must be bigger than 18
///
/// Returns the encrypted payload. (Rust has no default arguments, so the call
/// site passes [`MAX_PAYLOAD_SIZE`] like the Python default.)
pub fn _encrypt_payload(content: &[u8], device: &Object, record_size: usize) -> OdooResult<Vec<u8>> {
    // The private_key is an ephemeral ECDH key used only for a transaction
    let private_key = generate_private_key()?;
    let mut salt = [0u8; 16];
    rand::rng().fill_bytes(&mut salt);
    // generate key
    let (key, nonce) = _derive_key(&salt, &private_key, device)?;
    // AEAD_AES_128_GCM produces ciphertext 16 octets longer than its input plaintext.
    // Therefore, the unencrypted content of each record is shorter than the record size by 16 octets.
    // Valid records always contain at least a padding delimiter octet and a 16-octet authentication tag.
    let overhead = 1 + 16;
    let chunk_size = record_size - overhead;

    let mut body = Vec::new();
    let end = content.len();
    let aesgcm = Aes128Gcm::new_from_slice(&key)
        .map_err(|e| OdooError::internal(format!("invalid AES-GCM key: {e}")))?;
    let nonce = Nonce::from_slice(&nonce);
    let mut i = 0;
    while i < end {
        let next = usize::min(i + chunk_size, end);
        let padding: u8 = if (i + chunk_size) >= end { 0x02 } else { 0x01 };
        let mut record = Vec::with_capacity(next - i + 1);
        record.extend_from_slice(&content[i..next]);
        record.push(padding);
        body.extend_from_slice(&aesgcm.encrypt(nonce, record.as_slice()).map_err(aead_error)?);
        i += chunk_size;
    }

    let sender_public_key = private_key.public_key().to_encoded_point(false);

    // +-----------+-----------------+---------------------------+-------------------------------------------+
    // | salt (16) | record_size (4) | sender_public_key.len (1) | sender_public_key (sender_public_key.len) |
    // +-----------+-----------------+---------------------------+-------------------------------------------+
    // `struct.pack("!16sLB", salt, record_size, len(sender_public_key))`
    let mut header = salt.to_vec();
    header.extend_from_slice(&(record_size as u32).to_be_bytes());
    header.push(sender_public_key.as_bytes().len() as u8);
    header.extend_from_slice(sender_public_key.as_bytes());
    Ok([header, body].concat())
}

/// `ec.generate_private_key(ec.SECP256R1(), default_backend())`: a fresh
/// ephemeral P-256 key (the scalar comes from `rand` — p256 is built without
/// its `rand_core` feature).
fn generate_private_key() -> OdooResult<p256::SecretKey> {
    let mut scalar = [0u8; 32];
    rand::rng().fill_bytes(&mut scalar);
    p256::SecretKey::from_slice(&scalar)
        .map_err(|_| OdooError::internal("could not generate a P-256 private key"))
}

/// The AES-GCM encryption itself cannot fail on these inputs.
fn aead_error(e: aes_gcm::Error) -> OdooError {
    OdooError::internal(format!("AES-GCM encryption failed: {e}"))
}

/// `textwrap.shorten(text, width)`: fold the text to at most `width`
/// characters, dropping words from the end and appending the `" […]"`
/// placeholder (a small port of the textwrap behavior this logging needs).
fn _shorten(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        return text.to_string();
    }
    let placeholder = " […]";
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while !words.is_empty() {
        let candidate = format!("{}{placeholder}", words.join(" "));
        if candidate.chars().count() <= width {
            return candidate;
        }
        words.pop();
    }
    placeholder.trim().to_string()
}

/// `push_to_end_point(base_url, device, payload, vapid_private_key,
/// vapid_public_key, session)`: encrypt `payload` and POST it to the device
/// endpoint with its VAPID Authorization header.
///
/// https://www.rfc-editor.org/rfc/rfc8291
///
/// `session` is the `requests.Session` stand-in (`reqwest::Client`) the
/// callers share.
pub async fn push_to_end_point(
    base_url: &str,
    device: &Object,
    payload: &str,
    vapid_private_key: &str,
    vapid_public_key: &str,
    session: &reqwest::Client,
) -> OdooResult<()> {
    let endpoint = device
        .get("endpoint")
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the device has no endpoint"))?;
    let url = url::Url::parse(endpoint)
        .map_err(|e| OdooError::internal(format!("invalid push endpoint: {e}")))?;
    // The TDL ".invalid" is intended for use in online construction of domain names that are sure to be invalid and
    // which it is obvious at a glance are invalid.
    // https://datatracker.ietf.org/doc/html/rfc2606#section-2
    let host = url.host_str().unwrap_or_default().to_string();
    let netloc = match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host,
    };
    if netloc.ends_with(".invalid") {
        return Err(DeviceUnreachableError::error(DeviceUnreachableError::MESSAGE));
    }
    let mut jwt_claims = vals!({
        // aud: The "Audience" is a JWT construct that indicates the recipient scheme and host
        // e.g. for an endpoint like https://updates.push.services.mozilla.com/wpush/v2/gAAAAABY...,
        //      the "aud" would be https://updates.push.services.mozilla.com
        "aud": format!("{}://{}", url.scheme(), netloc),
        // sub: the sub value needs to be either a URL address. This is so that if a push service needed to reach out
        // to sender, it can find contact information from the JWT.
        "sub": base_url,
    });
    let token = crate::tools::jwt::sign(&mut jwt_claims, vapid_private_key, 12 * 60 * 60, crate::tools::jwt::Algorithm::Es256)?;
    let body_payload = payload.as_bytes();
    let payload = _encrypt_payload(body_payload, device, MAX_PAYLOAD_SIZE)?;
    //  Authorization header field contains these parameters:
    //  - "t" is the JWT;
    //  - "k" the base64url-encoded key that signed that token.
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert(
        reqwest::header::AUTHORIZATION,
        reqwest::header::HeaderValue::from_str(&format!("vapid t={token}, k={vapid_public_key}"))
            .map_err(|e| OdooError::internal(format!("invalid Authorization header: {e}")))?,
    );
    headers.insert(
        reqwest::header::CONTENT_ENCODING,
        reqwest::header::HeaderValue::from_static("aes128gcm"),
    );
    // The TTL is set to '60' as workaround because the push notifications
    // are not received on Edge with TTL ='0'.
    // Using the TTL '0' , the microsoft endpoint returns a 400 bad request error.
    // and we are sure that the notification will be received
    headers.insert("TTL", reqwest::header::HeaderValue::from_static("60"));

    let response = session
        .post(endpoint)
        .headers(headers)
        .body(payload)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .map_err(|e| OdooError::internal(format!("push notification failed: {e}")))?;
    let status_code = response.status().as_u16();
    if status_code == 201 {
        log::debug!(target: _LOGGER_NAME, "Sent push notification {}", endpoint);
    } else {
        let text = response.text().await.unwrap_or_default();
        let error_message_shorten = _shorten(&text, 100);
        log::warn!(
            target: _LOGGER_NAME,
            "Failed push notification {} {} - {}",
            endpoint,
            status_code,
            error_message_shorten,
        );

        // Invalid subscription
        if status_code == 404 || status_code == 410 {
            return Err(DeviceUnreachableError::error(DeviceUnreachableError::MESSAGE));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use base64::Engine as _;

    /// The browser side of the exchange: an ephemeral receiver key pair and
    /// its `keys` JSON, like the subscription data a service worker sends.
    fn device_and_receiver() -> (Object, p256::SecretKey) {
        let mut scalar = [0u8; 32];
        rand::rng().fill_bytes(&mut scalar);
        let receiver = p256::SecretKey::from_slice(&scalar).unwrap();
        let receiver_public = receiver.public_key().to_encoded_point(false);
        let keys = vals!({
            "p256dh": URL_SAFE_NO_PAD.encode(receiver_public.as_bytes()),
            "auth": URL_SAFE_NO_PAD.encode([7u8; 16]),
        });
        let mut device = Object::new();
        device.insert("endpoint".to_string(), Value::from("https://push.example.com/send/123"));
        device.insert("keys".to_string(), Value::from(serde_json::to_string(&Value::Object(keys)).unwrap()));
        (device, receiver)
    }

    /// The `p256dh`/`auth` strings of a device, decoded.
    fn browser_keys(device: &Object) -> (Vec<u8>, Vec<u8>) {
        let keys: Value = serde_json::from_str(device.get("keys").unwrap().as_str().unwrap()).unwrap();
        let keys = keys.as_object().unwrap();
        let p256dh = crate::tools::jwt::base64_decode_with_padding(keys.get("p256dh").unwrap().as_str().unwrap()).unwrap();
        let auth = crate::tools::jwt::base64_decode_with_padding(keys.get("auth").unwrap().as_str().unwrap()).unwrap();
        (p256dh, auth)
    }

    /// The RFC 8291 key schedule: the key derived for a device decrypts what
    /// `_encrypt_payload` encrypted for it.
    #[tokio::test]
    async fn encrypt_payload_round_trip() {
        let (device, receiver) = device_and_receiver();
        let content = b"Hello from the web push notification!".to_vec();
        let encrypted = _encrypt_payload(&content, &device, MAX_PAYLOAD_SIZE).unwrap();

        // header: salt (16) | record_size (4, big endian) | key len (1) | sender public key
        assert_eq!(encrypted.len(), ENCRYPTION_HEADER_SIZE + content.len() + ENCRYPTION_BLOCK_OVERHEAD);
        assert_eq!(&encrypted[16..20], &(MAX_PAYLOAD_SIZE as u32).to_be_bytes());
        assert_eq!(encrypted[20] as usize, 65);
        assert_eq!(encrypted[21], 0x04);

        // redo the browser side of the exchange
        let (p256dh, auth) = browser_keys(&device);
        let salt = &encrypted[..16];
        let sender_public = PublicKey::from_sec1_bytes(&encrypted[21..21 + 65]).expect("sender public key");
        let context = [
            b"WebPush: info\x00".as_slice(),
            p256dh.as_slice(),
            sender_public.to_encoded_point(false).as_bytes(),
        ]
        .concat();
        let shared_secret = diffie_hellman(&receiver.to_nonzero_scalar(), sender_public.as_affine());
        let ikm = shared_secret.raw_secret_bytes();
        let mut secret = [0u8; 32];
        let mut key = [0u8; 16];
        let mut nonce = [0u8; 12];
        Hkdf::<Sha256>::new(Some(&auth), &ikm).expand(&context, &mut secret).unwrap();
        Hkdf::<Sha256>::new(Some(salt), &secret).expand(b"Content-Encoding: aes128gcm\x00", &mut key).unwrap();
        Hkdf::<Sha256>::new(Some(salt), &secret).expand(b"Content-Encoding: nonce\x00", &mut nonce).unwrap();

        // decrypt the single record and drop the padding delimiter
        let aesgcm = Aes128Gcm::new_from_slice(&key).unwrap();
        let mut plaintext = aesgcm
            .decrypt(Nonce::from_slice(&nonce), &encrypted[ENCRYPTION_HEADER_SIZE..])
            .expect("record decrypts");
        let padding = plaintext.pop().expect("padding delimiter");
        assert_eq!(padding, 0x02);
        assert_eq!(plaintext, content);
    }

    /// A content longer than one record is split into full-size ciphertext
    /// records, the last one carrying the 0x02 delimiter.
    #[tokio::test]
    async fn encrypt_payload_multiple_records() {
        let (device, receiver) = device_and_receiver();
        let content = vec![b'x'; MAX_PAYLOAD_SIZE + 10];
        let encrypted = _encrypt_payload(&content, &device, MAX_PAYLOAD_SIZE).unwrap();
        let record_size = MAX_PAYLOAD_SIZE;
        let plain_per_record = record_size - ENCRYPTION_BLOCK_OVERHEAD;

        // every chunk is encrypted with its padding delimiter appended, so the
        // ciphertext is the header + the records (each chunk + overhead, the
        // overhead being the padding delimiter + the authentication tag)
        let mut expected_size = ENCRYPTION_HEADER_SIZE;
        let mut i = 0;
        while i < content.len() {
            let next = usize::min(i + plain_per_record, content.len());
            expected_size += (next - i) + ENCRYPTION_BLOCK_OVERHEAD;
            i += plain_per_record;
        }
        assert_eq!(encrypted.len(), expected_size, "header + one ciphertext per record");

        // every record decrypts with the same derived key and nonce, dropping
        // its padding delimiter
        let (p256dh, auth) = browser_keys(&device);
        let sender_public = PublicKey::from_sec1_bytes(&encrypted[21..21 + 65]).expect("sender public key");
        let context = [
            b"WebPush: info\x00".as_slice(),
            p256dh.as_slice(),
            sender_public.to_encoded_point(false).as_bytes(),
        ]
        .concat();
        let shared_secret = diffie_hellman(&receiver.to_nonzero_scalar(), sender_public.as_affine());
        let ikm = shared_secret.raw_secret_bytes();
        let mut secret = [0u8; 32];
        let mut key = [0u8; 16];
        let mut nonce = [0u8; 12];
        Hkdf::<Sha256>::new(Some(&auth), &ikm).expand(&context, &mut secret).unwrap();
        Hkdf::<Sha256>::new(Some(&encrypted[..16]), &secret).expand(b"Content-Encoding: aes128gcm\x00", &mut key).unwrap();
        Hkdf::<Sha256>::new(Some(&encrypted[..16]), &secret).expand(b"Content-Encoding: nonce\x00", &mut nonce).unwrap();
        let aesgcm = Aes128Gcm::new_from_slice(&key).unwrap();

        let mut decrypted = Vec::new();
        let records = content.len().div_ceil(plain_per_record);
        for (index, record) in encrypted[ENCRYPTION_HEADER_SIZE..].chunks(record_size).enumerate() {
            let plaintext = aesgcm
                .decrypt(Nonce::from_slice(&nonce), record)
                .unwrap_or_else(|e| panic!("record {index} decrypts: {e:?}"));
            let delimiter = plaintext.last().copied().expect("padding delimiter");
            assert_eq!(delimiter, if index + 1 == records { 0x02 } else { 0x01 }, "0x02 marks the final record");
            decrypted.extend_from_slice(&plaintext[..plaintext.len() - 1]);
        }
        assert_eq!(decrypted, content);
    }

    /// `_iv` builds the 12-byte nonce of a counter.
    #[test]
    fn iv_of_counter() {
        let base = [0u8; 12];
        assert_eq!(_iv(&base, 1), {
            let mut iv = vec![0u8; 4];
            iv.extend_from_slice(&1u64.to_be_bytes());
            iv
        });
        let base = [1, 2, 3, 4, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe];
        // `1 ^ 0xFFFFFFFFFFFFFFFE == 0xFFFFFFFFFFFFFFFF`
        assert_eq!(_iv(&base, 1), vec![1, 2, 3, 4, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff]);
    }

    /// `textwrap.shorten` keeps short texts and folds long ones with the
    /// placeholder.
    #[test]
    fn shorten_text() {
        assert_eq!(_shorten("short", 100), "short");
        let long = "a ".repeat(80) + "tail";
        let folded = _shorten(&long, 100);
        assert!(folded.chars().count() <= 100);
        assert!(folded.ends_with("[…]"), "{folded}");
        assert!(folded.starts_with("a "), "{folded}");
    }

    /// `push_to_end_point` on a `.invalid` endpoint raises
    /// `DeviceUnreachableError` without any HTTP call.
    #[tokio::test]
    async fn push_rejects_invalid_endpoint() {
        let device = vals!({
            "endpoint": "https://push.invalid/send",
        });
        let session = reqwest::Client::new();
        let error = push_to_end_point("https://www.odoo.com", &device, "hello", "", "", &session)
            .await
            .unwrap_err();
        assert!(DeviceUnreachableError::matches(&error), "{error}");
        assert_eq!(error.to_string(), DeviceUnreachableError::MESSAGE);
    }

    /// The full POST against a local endpoint: a 201 succeeds, a 410 raises
    /// `DeviceUnreachableError` (the caller then drops the subscription), a
    /// 500 is only logged.
    #[tokio::test]
    async fn push_to_end_point_status_codes() {
        for (status, reachable) in
            [("201 Created", true), ("410 Gone", false), ("500 Internal Server Error", true)]
        {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let response_status = status.to_string();
            std::thread::spawn(move || {
                let (mut sock, _) = listener.accept().unwrap();
                use std::io::{Read, Write};
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf);
                let response =
                    format!("HTTP/1.1 {response_status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                let _ = sock.write_all(response.as_bytes());
            });

            let (mut device, _receiver) = device_and_receiver();
            device.insert("endpoint".to_string(), Value::from(format!("http://{addr}/send")));
            let (private, public) = crate::tools::jwt::generate_vapid_keys().unwrap();
            let session = reqwest::Client::new();
            let result =
                push_to_end_point("https://www.odoo.com", &device, "hello", &private, &public, &session).await;
            if reachable {
                result.unwrap_or_else(|e| panic!("endpoint {status}: {e}"));
            } else {
                let error = result.unwrap_err();
                assert!(DeviceUnreachableError::matches(&error), "{status}: {error}");
            }
        }
    }
}
