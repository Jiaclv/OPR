//! Port of the hashing / signing part of `odoo/tools/misc.py`:
//! `freehash`, `consteq`, `hmac`, `hash_sign`, `verify_hash_signed`,
//! `limited_field_access_token`, `verify_limited_field_access_token`,
//! and the `_HashDict` hash helper (folded into `FrozenDict`).
//!
//! `zlib.adler32` (used by the field access tokens) is implemented here as
//! [`adler32`]. The JSON used inside signed tokens is rendered exactly like
//! Python's `json.dumps` (space-separated, ASCII-escaped) by
//! [`py_json_dumps`], so tokens produced by the Python server verify here and
//! vice versa.

use base64::Engine as _;
use hmac::Mac;
use sha1::Sha1;
use sha2::Sha256;

use chrono::{NaiveDateTime, TimeZone, Utc};

use odoo::prelude::*;

/// `odoo.tools.misc.hmac(hash_function=...)`: the hash functions used for
/// HMAC signatures (Python passes `hashlib.sha256` by default, some callers
/// pass `hashlib.sha1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HashFunction {
    Sha1,
    Sha256,
}

impl HashFunction {
    fn hex_digest(self, key: &[u8], message: &[u8]) -> OdooResult<String> {
        let hex = match self {
            HashFunction::Sha1 => {
                let mut mac = hmac::Hmac::<Sha1>::new_from_slice(key)
                    .map_err(|e| OdooError::internal(format!("invalid hmac key: {e}")))?;
                mac.update(message);
                hex::encode(mac.finalize().into_bytes())
            }
            HashFunction::Sha256 => {
                let mut mac = hmac::Hmac::<Sha256>::new_from_slice(key)
                    .map_err(|e| OdooError::internal(format!("invalid hmac key: {e}")))?;
                mac.update(message);
                hex::encode(mac.finalize().into_bytes())
            }
        };
        Ok(hex)
    }
}

/// `freehash(arg)`: a hash for any value. Python first tries `hash(arg)` and
/// falls back to structural hashing (`frozendict` for mappings, `frozenset`
/// of item hashes for iterables, `id()` otherwise). The Rust version always
/// hashes structurally and stably: mappings hash order-independently,
/// iterables hash like a `frozenset` (order-independent XOR), numbers hash
/// like Python (`hash(1) == hash(True) == hash(1.0)`).
///
/// The values differ from CPython's randomized hashes; only stability within
/// this server matters (cache keys).
pub fn freehash(arg: &Value) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    match arg {
        Value::Null => hasher.write_u8(0),
        Value::Bool(b) => hasher.write_i64(*b as i64),
        Value::Int(i) => hasher.write_i64(*i),
        Value::Float(x) => {
            // like Python, integral floats hash as integers
            if x.is_finite() && x.fract() == 0.0 && x.abs() < 9.0e18 {
                hasher.write_i64(*x as i64);
            } else {
                hasher.write_u64(x.to_bits());
            }
        }
        Value::Str(s) => hasher.write(s.as_bytes()),
        Value::Binary(b) => hasher.write(b),
        Value::Date(d) => hasher.write(d.to_string().as_bytes()),
        Value::Datetime(dt) => hasher.write(dt.to_string().as_bytes()),
        Value::Timedelta(t) => hasher.write_i64(t.total_micros()),
        Value::Array(items) | Value::Tuple(items) => {
            // hash(frozenset(...)): XOR of item hashes
            let mut combined: u64 = 0;
            for item in items {
                combined ^= freehash(item);
            }
            hasher.write_u64(combined);
        }
        Value::Object(o) => {
            // hash(frozendict): XOR of (key, value-hash) pairs
            let mut combined: u64 = 0;
            for (key, val) in o {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                kh.write(key.as_bytes());
                combined ^= kh.finish() ^ freehash(val);
            }
            hasher.write_u64(combined);
        }
    }
    hasher.finish()
}

/// `consteq = hmac.compare_digest`: compare two byte strings without leaking
/// timing information about their content (a length difference returns early,
/// like Python's `compare_digest`).
pub fn consteq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b) {
        diff |= x ^ y;
    }
    diff == 0
}

/// `consteq` on two ASCII strings.
pub fn consteq_str(a: &str, b: &str) -> bool {
    consteq(a.as_bytes(), b.as_bytes())
}

/// `hmac(env, scope, message, hash_function, secret=...)`: compute HMAC with
/// the `database.secret` config parameter as key.
///
/// The Python version retrieves `database.secret` from the environment
/// (`env['ir.config_parameter']`, the ORM); here the secret is a parameter —
/// see [`hmac_secret_from_env`], the `todo!()` stand-in for the ORM lookup.
/// The Python default `hash_function=hashlib.sha256` is
/// [`HashFunction::Sha256`]; pass it explicitly.
///
/// The message is signed as `repr((scope, message))`, exactly like Python.
pub fn hmac(scope: &str, message: &Value, secret: &[u8], hash_function: HashFunction) -> OdooResult<String> {
    if scope.is_empty() {
        return Err(OdooError::internal("Non-empty scope required"));
    }
    if secret.is_empty() {
        return Err(OdooError::internal("Non-empty secret required"));
    }
    let message_repr = Value::Tuple(vec![Value::from(scope), message.clone()]).py_repr();
    hash_function.hex_digest(secret, message_repr.as_bytes())
}

/// The `secret is None` branch of `misc.hmac`: read `database.secret` from
/// `env['ir.config_parameter'].get_str(...)`. Requires the ORM (odoo-orm
/// crate), unavailable in this unit.
pub fn hmac_secret_from_env(_env: &Value) -> OdooResult<Vec<u8>> {
    todo!("TODO(port): misc.py:1811 uses ir.config_parameter.get_str('database.secret') (unit odoo-orm)")
}

/// Python-style `json.dumps(value)` (defaults: `ensure_ascii=True`,
/// separators `(', ', ': ')`), used for the payload of signed tokens so that
/// tokens are byte-compatible with the Python implementation.
///
/// `bytes`, dates and datetimes have no JSON form (like Python, which raises
/// `TypeError`), so this returns an error for them.
pub fn py_json_dumps(value: &Value) -> OdooResult<String> {
    let mut out = String::new();
    py_json_write(value, &mut out)?;
    Ok(out)
}

fn py_json_write(value: &Value, out: &mut String) -> OdooResult<()> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(x) => {
            if x.is_nan() {
                out.push_str("NaN");
            } else if x.is_infinite() {
                out.push_str(if *x > 0.0 { "Infinity" } else { "-Infinity" });
            } else {
                out.push_str(&odoo::value::py_float_repr(*x));
            }
        }
        Value::Str(s) => py_json_write_str(s, out),
        Value::Binary(_) | Value::Date(_) | Value::Datetime(_) | Value::Timedelta(_) => {
            return Err(OdooError::internal(format!(
                "Object of type {} is not JSON serializable",
                value.type_name()
            )))
        }
        Value::Array(items) | Value::Tuple(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_json_write(item, out)?;
            }
            out.push(']');
        }
        Value::Object(o) => {
            out.push('{');
            for (i, (key, val)) in o.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                py_json_write_str(key, out);
                out.push_str(": ");
                py_json_write(val, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn py_json_write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c if (c as u32) > 0x7e => match c as u32 {
                // astral characters become a UTF-16 surrogate pair
                0x10000..=0x10FFFF => {
                    let v = c as u32 - 0x10000;
                    let high = 0xD800 + (v >> 10);
                    let low = 0xDC00 + (v & 0x3FF);
                    out.push_str(&format!("\\u{:04x}\\u{:04x}", high, low));
                }
                _ => out.push_str(&format!("\\u{:04x}", c as u32)),
            },
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `hash_sign(env, scope, message_values, expiration=None,
/// expiration_hours=None, *, secret=None)`: generate an urlsafe payload signed
/// with the HMAC signature for an iterable set of data. This feature is very
/// similar to JWT, but in a more generic implementation that is inline with
/// our previous hmac implementation.
///
/// Like [`hmac`], the secret is passed explicitly (the Python version falls
/// back to `database.secret` from the environment).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Expiration {
    /// A naive `datetime`, interpreted in the server's local timezone like
    /// Python's `datetime.timestamp()`.
    Datetime(NaiveDateTime),
    /// A `datetime.timedelta`, added to `now`.
    Timedelta(TimeDelta),
}

fn expiration_timestamp(expiration: Option<Expiration>) -> OdooResult<i64> {
    let now = chrono::Local::now().timestamp();
    match expiration {
        None => Ok(now),
        Some(Expiration::Timedelta(delta)) => Ok(now + delta.total_seconds() as i64),
        Some(Expiration::Datetime(dt)) => match chrono::Local.from_local_datetime(&dt).earliest() {
            Some(local) => Ok(local.timestamp()),
            None => Ok(dt.and_utc().timestamp()),
        },
    }
}

pub fn hash_sign(
    scope: &str,
    message_values: &Value,
    expiration: Option<Expiration>,
    expiration_hours: Option<i64>,
    secret: &[u8],
) -> OdooResult<String> {
    if expiration.is_some() && expiration_hours.is_some() {
        // Python: `assert not (expiration and expiration_hours)`
        return Err(OdooError::internal("expiration and expiration_hours are mutually exclusive"));
    }
    let expiration = if expiration_hours.is_some() {
        Some(Expiration::Timedelta(TimeDelta::from_hours(expiration_hours.unwrap())))
    } else {
        expiration
    };
    let expiration_timestamp = match expiration {
        None => 0,
        Some(_) => expiration_timestamp(expiration)?,
    };
    let message_strings = py_json_dumps(message_values)?;
    let hash_value = hmac(
        scope,
        &Value::from(format!("1:{message_strings}:{expiration_timestamp}")),
        secret,
        HashFunction::Sha256,
    )?;
    let mut token = vec![b"\x01"[0]];
    token.extend_from_slice(&expiration_timestamp.to_le_bytes());
    token.extend_from_slice(&hex::decode(&hash_value).map_err(|e| OdooError::internal(format!("bad hex: {e}")))?);
    token.extend_from_slice(message_strings.as_bytes());
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(token))
}

/// `verify_hash_signed(env, scope, payload, *, secret=None)`: verify and
/// extract data from a given urlsafe payload generated with [`hash_sign`].
///
/// Returns the payload values if the check was successful, `None` otherwise;
/// an unknown token version raises like the Python version (`ValueError` →
/// `Err`).
pub fn verify_hash_signed(scope: &str, payload: &str, secret: &[u8]) -> OdooResult<Option<Value>> {
    let token = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload.trim_end_matches('='))
        .map_err(|e| OdooError::internal(format!("invalid token: {e}")))?;
    if token.first() != Some(&b"\x01"[0]) {
        return Err(OdooError::internal("Unknown token version"));
    }
    if token.len() < 41 {
        return Err(OdooError::internal("invalid token: too short"));
    }
    let mut expiration_bytes = [0u8; 8];
    expiration_bytes.copy_from_slice(&token[1..9]);
    let expiration_value = i64::from_le_bytes(expiration_bytes);
    let hash_value = hex::encode(&token[9..41]);
    let message = String::from_utf8(token[41..].to_vec())
        .map_err(|e| OdooError::internal(format!("invalid token message: {e}")))?;
    let hash_value_expected = hmac(
        scope,
        &Value::from(format!("1:{message}:{expiration_value}")),
        secret,
        HashFunction::Sha256,
    )?;

    if consteq_str(&hash_value, &hash_value_expected)
        && (expiration_value == 0 || chrono::Local::now().timestamp() < expiration_value)
    {
        let json: serde_json::Value = serde_json::from_str(&message)
            .map_err(|e| OdooError::internal(format!("invalid token message: {e}")))?;
        return Ok(Some(Value::from_json(json)));
    }
    Ok(None)
}

/// `zlib.adler32(data)` (RFC 1950 Adler-32 checksum), used by the field
/// access tokens.
pub fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

/// `limited_field_access_token(record, field_name, timestamp=None, *,
/// scope)`: generate a token granting access to the given record and
/// field_name in the given scope.
///
/// The Python version takes an ORM record (`record._name`, `record.id`,
/// `record.env(su=True)` for the secret); this port takes the extracted
/// `(record_name, record_id, field_name, secret)` — the caller (the ORM unit)
/// supplies them from the record.
///
/// When `timestamp` is not specified, one is generated with a validity of at
/// least 14 days, deterministic within a 14-day period for a given
/// record/field combination, expiring after at most 42 days. The token
/// includes the timestamp in Python `hex()` format.
pub fn limited_field_access_token(
    record_name: &str,
    record_id: i64,
    field_name: &str,
    timestamp: Option<&str>,
    scope: &str,
    secret: &[u8],
) -> OdooResult<String> {
    let timestamp = match timestamp {
        Some(timestamp) if !timestamp.is_empty() => timestamp.to_string(),
        _ => {
            let unique_str = Value::Tuple(vec![
                Value::from(record_name),
                Value::from(record_id),
                Value::from(field_name),
            ])
            .py_repr();
            let two_weeks: i64 = 1_209_600; // 2 * 7 * 24 * 60 * 60
            let start_of_period = Utc::now().timestamp() / two_weeks * two_weeks;
            let adler32_max: u64 = 4_294_967_295;
            let jitter = two_weeks * (adler32(unique_str.as_bytes()) as i64) / (adler32_max as i64);
            format!("0x{:x}", start_of_period + 2 * two_weeks + jitter)
        }
    };
    let token = hmac(
        scope,
        &Value::Tuple(vec![
            Value::from(record_name),
            Value::from(record_id),
            Value::from(field_name),
            Value::from(timestamp.as_str()),
        ]),
        secret,
        HashFunction::Sha256,
    )?;
    Ok(format!("{token}o{timestamp}"))
}

/// `verify_limited_field_access_token(record, field_name, access_token, *,
/// scope)`: verify the given access_token grants access to field_name of
/// record. In particular, the token must have the right format, must be valid
/// for the given record, and must not have expired.
///
/// Returns whether the token is valid for the record/field_name combination
/// at the current date and time.
pub fn verify_limited_field_access_token(
    record_name: &str,
    record_id: i64,
    field_name: &str,
    access_token: &str,
    scope: &str,
    secret: &[u8],
) -> OdooResult<bool> {
    let timestamp = match access_token.rfind('o') {
        Some(pos) => &access_token[pos + 1..],
        None => access_token,
    };
    let regenerated = limited_field_access_token(record_name, record_id, field_name, Some(timestamp), scope, secret)?;
    let hex_timestamp = timestamp.trim_start_matches("0x");
    let expiration = i64::from_str_radix(hex_timestamp, 16)
        .map_err(|e| OdooError::internal(format!("invalid timestamp '{timestamp}': {e}")))?;
    let not_expired = chrono::Local
        .timestamp_opt(expiration, 0)
        .earliest()
        .map(|limit| chrono::Local::now() < limit)
        .unwrap_or(false);
    Ok(consteq_str(access_token, &regenerated) && not_expired)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &[u8] = b"secret-key";

    #[test]
    fn test_freehash_stability() {
        // order-independent for mappings and iterables
        assert_eq!(freehash(&v!({"a": 1, "b": 2})), freehash(&v!({"b": 2, "a": 1})));
        assert_eq!(freehash(&v!([1, 2, 3])), freehash(&v!([3, 2, 1])));
        // numbers hash like Python: 1 == True == 1.0
        assert_eq!(freehash(&Value::Int(1)), freehash(&Value::Bool(true)));
        assert_eq!(freehash(&Value::Int(1)), freehash(&Value::Float(1.0)));
        // different values hash differently
        assert_ne!(freehash(&Value::from("x")), freehash(&Value::from("y")));
        // stable across calls
        assert_eq!(freehash(&Value::from("x")), freehash(&Value::from("x")));
    }

    #[test]
    fn test_consteq() {
        assert!(consteq(b"abc", b"abc"));
        assert!(!consteq(b"abc", b"abd"));
        assert!(!consteq(b"abc", b"ab"));
        assert!(consteq_str("token", "token"));
        assert!(!consteq_str("token", "tokeN"));
    }

    #[test]
    fn test_hmac_deterministic_scoped() {
        // same scope+message+secret → same signature
        let s1 = hmac("auth", &Value::from("msg"), SECRET, HashFunction::Sha256).unwrap();
        let s2 = hmac("auth", &Value::from("msg"), SECRET, HashFunction::Sha256).unwrap();
        assert_eq!(s1, s2);
        // different scope → different signature (the whole point of scope)
        let s3 = hmac("other", &Value::from("msg"), SECRET, HashFunction::Sha256).unwrap();
        assert_ne!(s1, s3);
        // message is part of the signature
        let s4 = hmac("auth", &Value::from("other"), SECRET, HashFunction::Sha256).unwrap();
        assert_ne!(s1, s4);
        // sha1 variant differs from sha256
        let s5 = hmac("auth", &Value::from("msg"), SECRET, HashFunction::Sha1).unwrap();
        assert_ne!(s1, s5);
        assert_eq!(s5.len(), 40);
        assert_eq!(s1.len(), 64);
        // validations
        assert!(hmac("", &Value::from("m"), SECRET, HashFunction::Sha256).is_err());
        assert!(hmac("auth", &Value::from("m"), b"", HashFunction::Sha256).is_err());
    }

    #[test]
    fn test_py_json_dumps_matches_python() {
        // json.dumps({'a': 1, 'b': None}) == '{"a": 1, "b": null}'
        assert_eq!(py_json_dumps(&v!({"a": 1, "b": null})).unwrap(), "{\"a\": 1, \"b\": null}");
        // json.dumps([1, 'x', (2, 3)]) == '[1, "x", [2, 3]]'
        assert_eq!(py_json_dumps(&v!([1, "x", Value::Tuple(vec![Value::Int(2), Value::Int(3)])])).unwrap(), "[1, \"x\", [2, 3]]");
        // floats keep Python repr: json.dumps(1.0) == '1.0'
        assert_eq!(py_json_dumps(&Value::Float(1.0)).unwrap(), "1.0");
        // ensure_ascii: json.dumps('é') == '"\\u00e9"'
        assert_eq!(py_json_dumps(&Value::from("é")).unwrap(), "\"\\u00e9\"");
        // astral plane: json.dumps('😀') == '"\\ud83d\\ude00"'
        assert_eq!(py_json_dumps(&Value::from("\u{1F600}")).unwrap(), "\"\\ud83d\\ude00\"");
        // control chars: json.dumps('\x00') == '"\\u0000"'
        assert_eq!(py_json_dumps(&Value::from("\u{0}")).unwrap(), "\"\\u0000\"");
        // no JSON form for bytes/dates, like Python's TypeError
        assert!(py_json_dumps(&Value::binary(b"x")).is_err());
    }

    #[test]
    fn test_hash_sign_roundtrip() {
        let message = v!({"uid": 1, "aid": 42});
        let token = hash_sign("scope", &message, None, None, SECRET).unwrap();
        let verified = verify_hash_signed("scope", &token, SECRET).unwrap();
        assert_eq!(verified.as_ref(), Some(&message));
        // no padding in the token (Python rstrip('='))
        assert!(!token.contains('='));
        // wrong scope fails
        assert_eq!(verify_hash_signed("other", &token, SECRET).unwrap(), None);
        // wrong secret fails
        assert_eq!(verify_hash_signed("scope", &token, b"other-key").unwrap(), None);
        // tampered message fails (truncate: still valid base64, wrong hash)
        let tampered = &token[..token.len() - 4];
        assert_eq!(verify_hash_signed("scope", &tampered, SECRET).unwrap(), None);
    }

    #[test]
    fn test_hash_sign_expiration() {
        // expired token does not verify
        let expired = hash_sign(
            "scope",
            &Value::from("m"),
            Some(Expiration::Timedelta(TimeDelta::from_hours(-1))),
            None,
            SECRET,
        )
        .unwrap();
        assert_eq!(verify_hash_signed("scope", &expired, SECRET).unwrap(), None);

        // still-valid token verifies
        let valid = hash_sign(
            "scope",
            &Value::from("m"),
            Some(Expiration::Timedelta(TimeDelta::from_hours(1))),
            None,
            SECRET,
        )
        .unwrap();
        assert!(verify_hash_signed("scope", &valid, SECRET).unwrap().is_some());

        // expiration_hours
        let by_hours = hash_sign("scope", &Value::from("m"), None, Some(1), SECRET).unwrap();
        assert!(verify_hash_signed("scope", &by_hours, SECRET).unwrap().is_some());

        // both at once is rejected (Python assert)
        assert!(hash_sign("scope", &Value::from("m"), Some(Expiration::Timedelta(TimeDelta::ZERO)), Some(1), SECRET).is_err());
    }

    #[test]
    fn test_verify_hash_signed_bad_version() {
        // a token not starting with \x01 raises ValueError
        let bad = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode([2u8, 0, 0]);
        let err = verify_hash_signed("scope", &bad, SECRET).unwrap_err();
        assert!(err.to_string().contains("Unknown token version"));
    }

    #[test]
    fn test_adler32() {
        // zlib.adler32(b'abc') == 0x024d0127
        assert_eq!(adler32(b"abc"), 0x024d0127);
        assert_eq!(adler32(b""), 1);
        // zlib.adler32(b'Wikipedia') == 0x11E60398
        assert_eq!(adler32(b"Wikipedia"), 0x11E60398);
    }

    #[test]
    fn test_limited_field_access_token_roundtrip() {
        let token = limited_field_access_token("res.partner", 42, "image_1920", None, "web", SECRET).unwrap();
        // token = <64 hex chars>o0x<hex timestamp>
        assert!(token.contains('o'));
        assert!(token.rsplit('o').next().unwrap().starts_with("0x"));
        assert!(verify_limited_field_access_token("res.partner", 42, "image_1920", &token, "web", SECRET).unwrap());
        // wrong field / record / scope does not verify
        assert!(!verify_limited_field_access_token("res.partner", 42, "image", &token, "web", SECRET).unwrap());
        assert!(!verify_limited_field_access_token("res.partner", 43, "image_1920", &token, "web", SECRET).unwrap());
        assert!(!verify_limited_field_access_token("res.partner", 42, "image_1920", &token, "other", SECRET).unwrap());
        // deterministic within the period
        let token2 = limited_field_access_token("res.partner", 42, "image_1920", None, "web", SECRET).unwrap();
        assert_eq!(token, token2);
    }

    #[test]
    fn test_limited_field_access_token_expiry() {
        // expired explicit timestamp
        let old = format!("0x{:x}", Utc::now().timestamp() - 3600);
        let token = limited_field_access_token("res.partner", 1, "x", Some(&old), "s", SECRET).unwrap();
        assert!(!verify_limited_field_access_token("res.partner", 1, "x", &token, "s", SECRET).unwrap());
        // future timestamp is valid (only the HMAC decides validity)
        let future = format!("0x{:x}", Utc::now().timestamp() + 3600);
        let token = limited_field_access_token("res.partner", 1, "x", Some(&future), "s", SECRET).unwrap();
        assert!(verify_limited_field_access_token("res.partner", 1, "x", &token, "s", SECRET).unwrap());
    }
}
