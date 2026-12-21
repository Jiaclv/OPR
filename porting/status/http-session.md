# http-session
- Crate: odoo-http (unit crate `porting/tmp/units/http-session`)
- Source: odoo/http/session.py, odoo/http/geoip.py
- Status: complete (the gaps below are the explicit `todo!()`s — MaxMind
  reading and two model calls that cannot cross the Value calling
  convention; everything else of both files is ported)

## Ported
- session/mod.rs (the `session` module entry): the constants
  (`DEFAULT_LANG`, `SESSION_LIFETIME`, `SESSION_ROTATION_EXCLUDED_PATHS`,
  `SESSION_ROTATION_INTERVAL`, `SESSION_ROTATION_INTERVAL_HEADER_SKIP`,
  `SESSION_DELETION_TIMER`, `STORED_SESSION_BYTES`,
  `DEVICE_ACTIVITY_UPDATE_FREQUENCY`, the two regexes), the exceptions,
  `Session`, `Device`, and the module functions (`get_default_session`,
  `get_session_max_inactivity`, `authenticate`, `finalize`, `logout`,
  `touch`, `collapse_ip_address`, `get_device`, `update_device`,
  `update_device_fingerprint`, `update_session_token`, `check` with its
  `RequestOrEnv` union, `session_store()` / `_session_store()` over a
  `OnceLock`, `save_session`), plus `token_urlsafe` (the
  `secrets.token_urlsafe` stand-in, `os.urandom`-backed through rand's
  ThreadRng) and the `Ret`-unwrapping helpers. `Session` keeps the
  contract shape `Session(pub Object)`; reading goes through
  `Deref<Target = Object>`, writing through `set`/`remove`/`pop`/
  `setdefault`/`update`/`clear` (JSON round trip + dirty flag, like
  `__setitem__`), the six properties are typed getter/setter methods, and
  the bookkeeping slots (`sid`, `can_save`, `is_dirty`, `is_new`,
  `should_rotate`, `version`) are accessor methods over reserved keys of
  the map (see Deviations).
- session/store.rs: `SessionStore` — `new` (default path
  `<tempdir>/odoo_session_store`), `generate_key` (64 bytes ->
  86 urlsafe chars), `is_valid_session_id` (`_base64_urlsafe_re`), 
  `new_session` (the Python `new()`, renamed — `new` is the Rust
  constructor), `get_session_path` (`path/<sid[:2]>/<sid>`,
  `ValueError` -> `OdooError::internal`), `save` (atomic: a
  `mkstemp`-style temp file in the store root + `os.replace` rename with
  the create-dir retry; the move and the `0o644` chmod (unix only) are
  best effort, like the Python `suppress(OSError)`; the file holds
  `dict(session)` — data keys only), `delete`, `get` (`keep_sid`
  semantics, corrupt JSON -> empty session with the same sid, missing
  file -> empty session or new session, the `(mtime_ns, inode)` version
  stamped on success), `rotate` (soft: 42-char static prefix + `next_sid`
  tombstone + `deletion_time` + `gc_previous_sessions`, the
  adopt-a-concurrent-`next_sid` short cut; hard: new sid everywhere; the
  `threading.current_thread().req_ident` log line dropped), `vacuum`
  (`path/*/*` by mtime), `get_missing_session_identifiers` (first 42
  chars of the file names), `delete_from_identifiers`
  (`_session_identifier_re` guard + glob by prefix), `delete_old_sessions`
  (`gc_previous_sessions` + the deletion timer), `refresh` (the
  version-staleness reload, the `next_sid` chain, the `deletion_time`
  filter, keyed by the original sid), and the `shelve`->JSON replacement
  (`mkstemp` hand-rolled over `OpenOptions::create_new`, no `tempfile`
  dependency).
- geoip.rs: `GeoIpRecord` (the shape of `geoip2.models.City`/`Country` the
  Odoo code reads, `geoip_empty_record()` for `GEOIP_EMPTY_COUNTRY` /
  `GEOIP_EMPTY_CITY`), `AddressNotFoundError`, `GeoIpDb`
  (`Reader`/`Empty` — the `EmptyGeoDB` class), `open_geoip_db` (the
  `except (OSError, InvalidGeoipDatabase)` -> `Empty` fallback), 
  `_geoip_city_db` / `_geoip_country_db` (OnceLock stand-ins for
  `functools.cache`, reading `config.geoip_database` /
  `config.geoip_country_db`), and `GeoIP` (`new`, `city_record` /
  `country_record` as the cached properties — including the
  city-record-reuse shortcut of `_country_record` —, `country_name`,
  `country_code`, `is_found` (`__bool__`), `get` (the deprecated
  `__getitem__`, keys `country_name`/`country_code`/`city`/`latitude`/
  `longitude`/`region`/`time_zone`, `KeyError` for unknown keys)).

## Not ported (todo!() in code)
- geoip.rs `open_geoip_db` (geoip.py:37/48) and `GeoIpDb::country` /
  `GeoIpDb::city` (geoip.py:88/99) — reading a MaxMind database needs a
  MaxMind reader; the `maxminddb` crate is not in the dependencies.
  Suggested dependency: `maxminddb = "0.24"` (+ its `glob`-free usage in
  `_geoip_*_db`). Until then: a configured file that does not exist falls
  back on `GeoIpDb::Empty` exactly like the Python without databases; a
  file that *does* exist hits the `todo!()`.
- session/mod.rs `check` (session.py:445 and :453) —
  `env['res.device.log']._update_device(request)`: the base model method
  takes the `Request` object, which cannot cross the `Value`-only ORM
  calling convention (`Records::call`); the base addon cannot depend on
  odoo-http either. Needs an http hook like the RPC `RpcServices` one
  (see For the integrator).

## Dropped (no Rust equivalent needed)
- `Session.__slots__` — the port carries the slots as accessor methods
  over reserved keys of the session map (see Deviations), not as
  `__slots__`.
- `SessionStore.session_cls` — a single `Session` type in the port, the
  class parameter has no purpose.
- geoip.py `__getattr__` — no dynamic attribute dispatch in Rust; the
  callers use `country_record()` / `city_record()` fields directly (the
  two properties the Odoo code reads — `country.name`, `city.name` — are
  available on the records).
- geoip.py `__iter__` / `__len__` (both raise
  `NotImplementedError`) and the `DeprecationWarning` plumbing — the
  ported `get()` logs a warning instead (the port has no warnings
  module).
- session.py imports (`contextlib.suppress` -> `let _ =` / `is_ok()`
  guards; `glob` -> `read_dir` walks; `shelve`, `zlib.adler32` ->
  `odoo_tools::misc::hash::adler32`).

## Deviations from the Python behaviour
- **`Session::clear` and the slots.** `clear()` removes the data keys and
  keeps the bookkeeping keys (the Python slots survive `clear` untouched,
  `is_new` included).
- **Session bookkeeping in reserved map keys.** The contract type must
  keep the shape `Session(pub Object)` (docs/HTTP_DESIGN.md §3; http-core
  constructs it as `Session(Object::new())`), so the Python object's
  slots (`sid`, `can_save`, `is_dirty`, `is_new`, `should_rotate`,
  `version`) live in the same map under keys starting with a NUL
  character (`"\0sid"`, ...), impossible to collide with JSON keys. The
  accessors (`sid()`, `can_save()`, `is_dirty()`, ...) hide them;
  `Session::len`/`keys`/`iter`/`contains`/`data` and `SessionStore::save`
  skip them, so `dict(session)` (and the session file) holds exactly the
  Python data keys. Reading the map raw (`Deref`, the pub `.0` field)
  sees the reserved keys.
- `SessionExpiredException` / `CheckIdentityException` map onto
  `OdooError::access(...)` — the variant with the same HTTP status as
  Python's `http_status = FORBIDDEN` (403). The exception *type* is
  carried by the message instead: `is_session_expired(&OdooError)`
  recognizes the two messages `check` raises (`SESSION_TOO_OLD`,
  `SESSION_TOKEN_MISMATCH`); the dispatchers of http-dispatch should use
  it for their `isinstance(exc, SessionExpiredException)` branches.
  `CheckIdentityException` is raised by addons that are not ported yet
  and cannot be told apart from a plain expiry yet — a dedicated
  `OdooError` variant would be the clean fix (docs decision).
- `authenticate` compares `request.session is session` by **session id**
  (the request stores a clone; there is no object identity).
- `authenticate`'s `wsgienv['base_location']` is
  `http://{request.httprequest.host()}`: the port's raw request carries
  no WSGI `url_scheme`, so the scheme is assumed to be http (behind TLS a
  proxy header scheme would be needed). `environ['REMOTE_ADDR']` maps to
  `httprequest.remote_addr`, `HTTP_HOST` to the Host header.
- `check` with a session whose `session_token` is missing or not a
  string logs the session out and raises the session-expired error;
  Python's `consteq` (hmac.compare_digest) would raise `TypeError` (a
  500). Corrupt-session edge case only.
- `save_session` treats a missing `create_time` as "never rotate"
  (`unwrap_or(f64::INFINITY)`) where Python would raise `KeyError`;
  `env` resolution mirrors the Python `request.env` *attribute*: the
  port's `request.env()` error becomes `None` (get_session_max_inactivity
  then returns SESSION_LIFETIME, as in the Python nodb flow).
- `SessionStore::new` swallows a failing `os.makedirs` of the default
  path (`let _ = create_dir_all`); the Python constructor propagates it.
  Saves fail loudly afterwards either way.
- `get` on a session file that contains valid JSON that is not an object
  (e.g. a list) yields the empty session (same sid); the Python would
  raise `TypeError` out of `get` (only `ValueError` is caught there).
- The `version` of a loaded session is `(mtime_ns, inode)` on unix and
  `(mtime_ns, 0)` on Windows (`std` has no portable inode; `save` always
  writing a new file keeps the staleness check meaningful).
- `save`'s `os.chmod(path, 0o644)` is applied on unix only (no POSIX
  permission bits on Windows).
- http-core's `dump_cookie` (response.rs, not this unit) quotes cookie
  values containing `_` (its `cookie_value_needs_quoting` allow-list is
  missing `_`; werkzeug's `_cookie_no_quote_re` has `\w`). Session ids
  contain `_`, so the prepared `session_id` cookie value arrives quoted
  (`session_id="a_b..."`) — valid per RFC 6265 but not byte-identical to
  the Python. The save_session test compares quote-free; http-core should
  add `b'_'` to the allow-list.
- `get_device` uses an empty string when `remote_addr` is absent where
  the Python would crash building the device key (`None.encode()`); the
  ported flow always has a peer address.
- `check` calls `res.device.log._update_device` **without** the request
  argument (the todo above) — until the integrator wires the hook, the
  device log entry is skipped with a panic (`todo!`), not silently.
- geoip.rs: the `geoip2.database.Reader(path)` constructor is stood in by
  an existence check of the file (`std::fs::metadata`): a missing file
  gives the `EmptyGeoDB` fallback like the Python, but a *corrupt but
  present* file is only detected when the reader is ported (the Python
  fails at construction time).

## Dependencies added
- `rand = { workspace = true }` in `crates/core/odoo-http/Cargo.toml`
  (AGENTS.md rule 2, one appended line): `secrets.token_urlsafe` needs
  OS-grade randomness for `generate_key` and `_device_salt`
  (`rand::rng()` is the ThreadRng CSPRNG). `rand = "0.9"` is in
  `[workspace.dependencies]`. Nothing else added (no `tempfile`: the
  unit's `mkstemp` and the tests' scratch dirs are hand-rolled over
  `std::fs`; no `maxminddb`, see the todo above).

## For the integrator
- `requestlib.rs` (unit http-core) mirrors `STORED_SESSION_BYTES` (42)
  and `DEFAULT_LANG` ("en_US") as local consts because it compiled before
  this unit landed: delete the mirrors and
  `use crate::session::{DEFAULT_LANG, STORED_SESSION_BYTES};` — the
  official definitions now live in session/mod.rs.
- The session module entry is `src/session/mod.rs` (with
  `src/session/store.rs` beside it); `lib.rs` keeps `pub mod session;`
  unchanged. `__init__.py`'s re-exports (`from .session import ...`) can
  now be added to root.rs: `Session` (already re-exported),
  `SessionExpiredException`/`CheckIdentityException` -> the
  `session_expired` / `check_identity` constructors + `is_session_expired`
  for the dispatchers' `isinstance` branches, `session_store`,
  `save_session`, `logout`, `get_default_session`,
  `get_session_max_inactivity`.
- The unit scratch crate needed two manual harness fixes (the generator
  will reproduce them from the crate manifest): `rand = "0.9"` appended
  to `porting/tmp/units/http-session/Cargo.toml`, and the `dispatcher.rs`
  include added to its `src/lib.rs` (requestlib imports
  `crate::dispatcher`; the generated lib.rs only had `routing_map`).
  `session.rs` was renamed to `session/mod.rs` because a `#[path]`-included
  non-`mod.rs` file anchors its child modules in its own directory (the
  unit crate could not find `session/store.rs`).
- `res.device.log._update_device(request)`: give the base addon a way to
  reach the request (an odoo-http hook set at server start, like
  `RpcServices`, or pass the device data as `Value`s and move the
  session-device logic into the hook) and replace the two `todo!()`s in
  `check`.
- The dispatchers' `handle_error` needs
  `crate::session::{logout, session_store, get_session_max_inactivity,
  is_session_expired, check_identity}` to port dispatcher.py:280-301
  (redirect to /web/login, rotate when the user was connected) and
  dispatcher.py:285 (`/web/session/identity` redirect for the check
  identity case — the identity exception is not distinguishable yet).
- router.py `_set_session_and_dbname`:
  `session_store().get(sid, true)`, then
  `for (key, val) in get_default_session(): session.setdefault(key,
  val)`, `session.context_mut()` for the lang, `session.set_db(...)`,
  `session.set_is_dirty(false)`, `request.set_session(session)` +
  `request.set_session_id(session.sid().to_string())`. The dispatcher's
  pre_dispatch: `request.session_mut()`-style
  `sess.set_can_save(sess.can_save() && routing save_session)` (clone the
  session, change it, `set_session` it back), post_dispatch:
  `save_session(request, None)`.
- `odoo-tools::misc::get_lang(&Value, Option<&str>)` is itself a
  `todo!()` of the tools port; `authenticate` calls it for the
  `update_context(lang=...)` — it panics until `res.lang` lands.
- Suggested new dependency when the geoip reading is ported:
  `maxminddb = "0.24"` in `[workspace.dependencies]` +
  `crates/core/odoo-http/Cargo.toml` (replaces the `todo!()`s of
  `open_geoip_db` / `GeoIpDb::country` / `GeoIpDb::city`).
- Verification state at hand-off: `u.cmd http-session check` passes
  (zero errors; its single warning is in `routing_map.rs` — the
  http-routing unit). `u.cmd http-session test` cannot run yet: it
  compiles `routing_map/tests.rs`, which was still broken (58 errors, 9
  warnings — every one of them in that file, none in this unit's files)
  after the http-routing agent's last save. This unit's files
  (`session/mod.rs`, `session/store.rs`, `geoip.rs`) are zero errors /
  zero warnings in both profiles and all 41 of their tests are green via
  a throwaway harness (`porting/tmp/verify-http-session`, contract stubs
  of routing_map / dispatcher; 77/77 tests pass including http-core's
  36). Re-run `u.cmd http-session test` once routing_map/tests.rs
  compiles; delete the throwaway harness after integration.
- The unit crate files were also renamed during verification: `session.rs`
  -> `session/mod.rs` (the `#[path]` anchor problem above) — this unit's
  entry in `porting/tmp/units/http-session/src/lib.rs` points at
  `session/mod.rs` accordingly, and `dispatcher.rs` was added to its
  built-on list (requestlib imports it).
