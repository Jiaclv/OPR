# base-ir-mail-server
- Crate: odoo_addon_base (`crates/addons/base/src/models/ir_mail_server.rs` + `ir_mail_server/` submodule directory)
- Source: addons/base/models/ir_mail_server.py (all, 967 lines)
- Status: partial — every symbol is ported; only the **live SMTP/TLS network I/O** stays
  `todo!()` (needs the SMTP client `lettre`, present in `[workspace.dependencies]` but not yet
  in this crate's dependency list)

## Ported
- ir_mail_server.rs: the `IrMailServer` (`ir.mail_server`) ModelDef with all 14 fields and the
  `_certificate_requires_tls` SQL constraint (name derived from the attribute name, as
  `orm/table_objects.py::TableObject.__set_name__` does), and the 26 methods of the Python
  class in file order: `_compute_smtp_authentication_info`, `_check_smtp_ssl_files`, `write`
  (archive protection + both UserError messages), `_active_usages_compute`, `_get_max_email_size`,
  `_get_test_email_from`, `_get_test_email_to`, `test_smtp_connection` (portable part:
  test-email lookups, `connect` call, client-action dict), `_disable_send`,
  `_connect__` (full parameter resolution: record / CLI / config, `is_cli_server`,
  `smtp_ssl` -> STARTTLS, IDNA'd smtp_user, from_filter/mail_server_name stash),
  `_check_forced_mail_server`, `_smtp_login__`, `_build_email__`, `_get_default_bounce_address`,
  `_get_default_from_address`, `_get_default_from_filter`, `_prepare_email_message__`
  (bounce/encapsulation/spoofing/`extract_rfc2822_addresses` envelope),
  `_alter_message__` (X-Forge-To / X-Msg-To-Add / X-Msg-Cc-Add), `_prepare_smtp_to_list`
  (validated/skip context keys), `send_email` (test-mode short-circuit +
  MailDeliveryException mapping), `_find_mail_server_allowed_domain`, `_find_mail_server`
  (full matching algorithm: normalization, per-address/domain `first_match`, active filter,
  fallback filter, notifications email, no-from_filter fallback, CLI fallback with warnings),
  `_filter_mail_servers_fallback`, `_match_from_filter`, `_parse_from_filter`,
  `_onchange_encryption`. Module-level helpers: `SMTP_TIMEOUT`, the message constants
  (`NO_VALID_RECIPIENT`/`NO_FOUND_FROM`/`NO_FOUND_SMTP_FROM`/`NO_VALID_FROM`), `is_ascii`,
  `extract_rfc2822_addresses`, `address_pattern`.
- ir_mail_server/email_message.rs: the `email.message.EmailMessage` + `email.policy.SMTP`
  stand-in — ordered headers (`set`/`get`/`del`/`replace_header`/`add_header`), `set_content`,
  `add_alternative`, `add_attachment` (+ message/rfc822), Content-Transfer-Encoding choices
  (7bit / base64 / quoted-printable), MIME-Version placement, RFC 2047 encoding of display
  names and subjects, the no-fold rule for identification headers, `as_string` (CRLF),
  header-block parsing (`BytesParser` for `send_email`), `make_msgid`, RFC 2822 `Date`.
- ir_mail_server/smtp.rs: the `smtplib.SMTP` connection stand-in (`SmtpSession`) carrying the
  `from_filter` / `smtp_from` / `mail_server_name` attributes `_connect__` stores plus the
  connection parameters; the live-session operations are the honest `todo!()`s.
- Tests (29; 26 pass, 3 ignored): `test_is_ascii`, `test_extract_rfc2822_addresses`,
  `test_parse_from_filter`, `test_mail_server_match_from_filter` (full Python table of
  `TestIrMailServer.test_mail_server_match_from_filter`), `test_assert_base_values`
  (port of `EmailConfigCase.test_assert_base_values`), `test_get_test_email_to`,
  `test_default_email_from` (port of `EmailConfigCase.test_default_email_from`),
  `test_bpo_34424_35805` (wire format, identification headers not folded, RFC 2047 names),
  `test_content_alternative_correct_order`, `test_content_mail_body` (the 5 bodies incl. the
  `mail_examples.py` MISC_HTML_SOURCE / QUOTE_THUNDERBIRD_HTML and their html2plaintext
  expectations), `test_mail_add_cc` (X-Msg-Cc-Add/X-Msg-To-Add table),
  `test_eml_attachment`, `test_send_email_test_mode`,
  `test_message_round_trip_through_value_boundary`; email_message.rs unit tests
  (set_content/alternatives/attachments wire formats vs probed CPython output, header
  operations, encoding choices, parse round-trip, make_msgid/boundary/Date shapes).

## Not ported (todo!() in code)
- `test_smtp_connection` — the probe steps (smtplib.SMTP mail/rcpt/putcmd/getreply and the
  ssl/socket error mapping) need a live session (ir_mail_server.py:295).
- `_connect__` certificate branches — the TLS client-certificate context
  (PyOpenSSLContext + load_pem_x509_certificate + load_pem_private_key) needs a TLS stack with
  client auth (lettre 0.11 + rustls) (ir_mail_server.py:409, :459). The connection opening
  itself is deferred to `SmtpSession::send_message`.
- `_smtp_login__` — logs into a live session; the connection object cannot cross the `Value`
  boundary; `SmtpSession::login` is the Rust entry point and this method is the override seam
  for the `mail` module (ir_mail_server.py:513).
- The registered `send_email` / `_prepare_email_message__` wrappers reject a pre-established
  `smtp_session` argument (it cannot cross the `Value` boundary); the typed `*_impl` functions
  accept it directly (ir_mail_server.py:777, :643).
- `_allow_sudo_commands = False` — no equivalent attribute on `ModelMeta` yet; integrator:
  consider adding it to ModelMeta/model dispatch (ir_mail_server.py:128).
- `_verify_check_hostname_callback` — no signature kept: its parameters are pyOpenSSL types
  (`cnx`, `x509`, …) with no port; belongs with the future TLS stack (ir_mail_server.py:105).

## Dropped (no Rust equivalent needed)
- `_print_debug` + `smtplib.SMTP._print_debug` monkeypatch — smtplib monkeypatching
  (ir_mail_server.py:52).
- `WriteToLogger` + `smtplib.stderr` monkeypatch — smtplib monkeypatching
  (ir_mail_server.py:78).
- `IdentificationFieldsNoFoldPolicy`, `_noFoldPolicy`, `_maxFoldPolicy`, and the global
  `email.policy.SMTP` replacement — Python email.policy folding objects; the behavior that
  matters (identification headers never folded) is implemented directly in
  `email_message.rs` (ir_mail_server.py:59-75).
- In `_onchange_encryption`: the `smtplib.__all__` warning branch (checks the Python stdlib
  smtplib module; never triggers on modern Python) (ir_mail_server.py:959).

## Deviations from the Python behaviour
- `_disable_send` returns `!registry.ready` only: `modules.module.current_test` (the
  test-harness global of odoo/modules/module.py) has no port yet (unit modules-loading).
- The email message crosses the `Value` boundary as **raw RFC 2822 bytes** (`Value::Binary`):
  `_build_email__` returns the serialized message, `send_email` / `_prepare_email_message__` /
  `_alter_message__` parse it back (headers parsed, body kept verbatim). The typed `*_impl`
  functions exchange `EmailMessage` directly.
- `Ret`-boundary shapes: `_find_mail_server` returns `[mail_server_ids | [], email_from | null]`
  and accepts `mail_servers` as a list of ids — a `Ret` cannot carry a recordset plus data
  (docs/ORM_DESIGN.md §14; Python's `None` = empty id list). Same convention for
  `_filter_mail_servers_fallback` (ids in, recordset out) and `_check_forced_mail_server`
  (mail server passed by id, browsed in superuser mode as the Python caller does).
- `_connect__` returns `null` (the live connection object is not representable as a `Value`);
  internal callers use the typed `connect_impl`.
- `_active_usages_compute` returns `{server_id: [str]}` as a `Value::Object` keyed by the
  decimal string of the id.
- `_find_mail_server_allowed_domain` returns `Value::Bool(true)` for `fields.Domain.TRUE`
  (domains travel as `Value`s).
- `_connect__` connects lazily (smtplib connects eagerly in the constructor); with a
  lazily-connected client, the login carries the credentials on the session.
- No header folding at all: identification headers never folded (as the monkeypatch requires);
  user-defined headers are not folded either (CPython folds at 998) and long subjects stay on
  one line with a single encoded-word (CPython splits into several).
- Non-ASCII characters in an address `addr-spec` are sent raw (UTF-8, SMTPUTF8-style) instead
  of CPython's `=?utf-8?b?...?=`-in-domain trick.
- Consecutive non-ASCII display-name words become separate `q` encoded-words (CPython merges
  them into one `b` encoded-word).
- IDNA encoding goes through `odoo_tools::mail::formataddr` (the `url` crate), which accepts
  underscore hostnames Python's `idna.encode` rejects — `extract_rfc2822_addresses` keeps those
  candidates (documented by a test).
- `make_msgid` hostname comes from `COMPUTERNAME`/`HOSTNAME` (`localhost` fallback) instead of
  `socket.getfqdn()`; the random parts are std-seeded (`RandomState`), not `random`/`urandom`.
- `MailDeliveryException` becomes `OdooError::internal` through `mail_delivery_exception`
  (single mapping point); the SMTPServerDisconnected passthrough is lost in that mapping.
- Content-Transfer-Encoding details: base64 wrapped at 76 columns, quoted-printable soft breaks
  at 75 — corner cases of CPython's encoders are not reproduced bit-for-bit.
- Logging goes through `odoo::netsvc::Logger::new("odoo.addons.base.models.ir_mail_server")`
  because the `log` crate is not in this crate's dependency list (PORTING_GUIDE §10 prefers
  `log::` macros).
- `extract_rfc2822_addresses` takes `Option<&str>` (Python takes any falsy value).
- Tests `test_compute_smtp_authentication_info` / `test_onchange_encryption` are
  `#[ignore = "needs Registry::field_computed (unit orm-registry)"]` (the ORM shim's
  `field_set` still panics there); `test_mail_server_get_test_email_from` is
  `#[ignore = "needs PostgreSQL"]`.

## Dependencies added
- none (see "For the integrator" for the missing ones).

## For the integrator
- Add `lettre = { workspace = true }` to `crates/addons/base/Cargo.toml`, then replace the SMTP
  `todo!()`s: `SmtpSession::{send_message, mail, rcpt, data, quit, close}`, the two certificate
  branches of `connect_impl`, `_smtp_login__`, and the probe body of `test_smtp_connection`
  (its error-to-UserError mapping). Python opens the connection eagerly in `_connect__` — do
  the transport connect there, not on first send.
- Replace the `disable_send` deviation with
  `odoo_modules::module::current_test() || !recs.env().registry().ready` once the test-harness
  global exists (unit modules-loading).
- `MailDeliveryException` has no `OdooError` variant; give it one (or an equivalent) so
  `mail.mail` can catch delivery failures specifically — `mail_delivery_exception` is the only
  mapping point.
- Override seams other units hook: `_smtp_login__` (mail OAuth login), `_active_usages_compute`
  (mail: archive-in-use usages, dict keyed by id string), `_find_mail_server_allowed_domain`
  and `_filter_mail_servers_fallback` (mail: restrict the default servers; ids convention).
- The message-over-Value protocol is raw RFC 2822 bytes (`_build_email__` -> `send_email`);
  the mail unit's `mail.mail.send()` should follow it (or call the typed `*_impl` functions
  once the units are merged in one crate).
- Add `log` (workspace) to `crates/addons/base/Cargo.toml` to switch the two `_find_mail_server`
  warnings to `log::warn!(target: "odoo.addons.base.models.ir_mail_server", ..)`.
- `_allow_sudo_commands = False` is not modelled by `ModelMeta` (see above).
