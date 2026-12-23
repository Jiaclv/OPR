# mail-tls-web_push
- Crate: odoo_addon_mail
- Source: addons/mail/tools/jwt.py, addons/mail/tools/web_push.py
- Status: complete

## Ported
- tools/jwt.rs: `InvalidVapidError`, `Algorithm` enum (Es256/Hs256 with `value()`),
  `_generate_keys`, `generate_vapid_keys`, `base64_decode_with_padding`,
  `_generate_jwt`, `sign` (adds `exp` to the claims object, like Python),
  `verify` (format/alg/signature/exp checks with the Python messages) + 7 tests.
- tools/web_push.rs: `MAX_PAYLOAD_SIZE`, `ENCRYPTION_HEADER_SIZE`,
  `ENCRYPTION_BLOCK_OVERHEAD`, `PUSH_NOTIFICATION_TYPE`, `PUSH_NOTIFICATION_ACTION`,
  `DeviceUnreachableError`, `_iv`, `_derive_key` (ECDH P-256 + HKDF-SHA256),
  `_encrypt_payload` (AES128GCM records), `push_to_end_point` (`async fn`, reqwest) +
  6 tests (RFC 8291 round trip, multi-record, .invalid endpoint, status codes against
  a local mock server).

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- `_generate_keys(key_encoding, key_format)` parameters — the Python only picks the
  serialization of the public key; both call sites use X9.62/uncompressed, which the
  port hardcodes.
- The `case _:` arms raising `ValueError(f"Unsupported algorithm: ...")` in
  `_generate_jwt`/`verify` — `Algorithm` is a 2-variant enum, the case is
  unrepresentable.
- `import logging as logger` machinery — `_logger` → `log` macros with target
  `odoo.addons.mail.tools.web_push`.
- `functools`/`json`/`struct`/`math`/`binascii`/`time` imports — stand-ins listed in
  the deviations below.

## Deviations from the Python behaviour
- `InvalidVapidError` / `DeviceUnreachableError` are `Exception` subclasses in
  Python; the port models them as marker structs (`InvalidVapidError::error()` /
  `DeviceUnreachableError::error()` build `OdooError::internal`, `.matches(&e)` is the
  `except` equivalent). Their messages are exactly the Python ones.
- The JOSE header and claims are serialized compactly by serde_json
  (`{"a":1}` instead of Python json.dumps' `{"a": 1}`); token bytes therefore differ
  from Python's but remain valid JWTs — sign/verify are self-consistent, receivers
  parse the JSON.
- `base64_decode_with_padding` uses a padding-indifferent URL-safe engine instead of
  appending `==`; it accepts both padded and unpadded input like the Python decoder.
- `push_to_end_point` is `async fn` and takes a `&reqwest::Client` (the
  `requests.Session` of the caller). Network failures raise `OdooError::internal`.
- `textwrap.shorten(text, 100)` is reimplemented as `_shorten` (drops words from the
  end and appends ` […]`, per the textwrap docs) for the failure log only.
- `os.urandom` / `ec.generate_private_key` randomness comes from `rand` (p256 is
  built without its `rand_core` feature, so `SecretKey::random` is unavailable).
- Python `push_to_end_point` logs and returns `None` on non-201 statuses (only 404 /
  410 raise); the port returns `Ok(())` likewise.

## Dependencies added
- (none beyond the crate's existing list: p256, hkdf, aes-gcm, hmac, sha2, rand,
  base64, reqwest, url — all in crates/addons/mail/Cargo.toml already)

## For the integrator
- The generated unit crate `porting/tmp/units/mail-tls-web_push/src/lib.rs` had a
  path bug: inside the nested `pub mod tools { #[path = "../../../../../..."] }` the
  path base is `src/tools/`, so five `..` land in `porting/crates/...` (nonexistent).
  Fixed to six `../` in that scratch lib.rs only (the real crate is untouched).
- `models/mail_push_device.py` (raises InvalidVapidError) and `models/mail_push.py`
  (catches DeviceUnreachableError) should use `crate::tools::jwt::InvalidVapidError` /
  `crate::tools::web_push::DeviceUnreachableError` with their `error()` / `matches()`
  helpers.
- `push_to_end_point` awaits a `reqwest::Client` — the mail models/cron unit calling
  it must be async and share one client.
- The scratch unit crate `porting/tmp/units/mail-tls-jwt/` also exists (generated
  before jwt.py was folded into mail-tls-web_push); this task did not use it.
