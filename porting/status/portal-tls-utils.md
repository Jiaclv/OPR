# portal-tls-utils
- Crate: odoo_addon_portal (`crates/addons/portal/src/utils.rs`)
- Source: addons/portal/utils.py (complete)
- Status: complete

## Ported
- utils.rs: `validate_thread_with_hash_pid` (`not _hash or not pid` guard,
  `int(pid)`, the `consteq(_hash, thread._sign_token(pid))` comparison, the
  `thread._portal_get_parent_hash_token(pid)` fallback and the
  `parent_sign_token and consteq(...)` result),
  `validate_thread_with_token` (`token and consteq(token,
  thread[thread._mail_post_token_field] or '')`) and `get_portal_partner`
  (the hash branch browses `thread.env["res.partner"].sudo()` with the pid,
  the token branch takes `thread._mail_get_partners()[thread.id][:1]`,
  otherwise the empty `res.partner` recordset). `consteq` is
  `odoo_tools::misc::consteq_str`; every model call goes through the dynamic
  `recs.call(..)` (`call_value` helper — recordsets cross as ids).
- Tests (6): the falsy-input short circuits, the hash match / mismatch /
  string-pid path, the Python `ValueError` of `int(pid)` on a non-number,
  the token match / mismatch / falsy token, the three `get_portal_partner`
  branches and the `KeyError` surface for a thread without a
  `_mail_get_partners()` entry — against a fixture registry whose
  `test.thread` model registers the three helpers as `method!` stubs and
  seeds the token field cache (no database).

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- none.

## Deviations from the Python behaviour
- `_hash` is named `hash` (the Python underscore only dodges the `hash`
  builtin); `hash` / `pid` / `token` come in as `&Value` (request params are
  strings or ints over RPC).
- The two validators return `bool`: Python returns `parent_sign_token and
  consteq(...)` / `token and consteq(...)` — the falsy operand itself or the
  comparison — and every caller uses the result as a boolean.
- `thread._mail_post_token_field` (the class attribute of
  portal/models/mail_thread.py:13) is read as the constant
  `MAIL_POST_TOKEN_FIELD = "access_token"`: the port has no per-class
  attribute slot yet, and the attribute is defined exactly once in the
  source tree — no model overrides it.
- `_mail_get_partners()` crosses the dynamic call as an object keyed by the
  decimal id string with the partner ids (the recordset convention,
  docs/ORM_DESIGN.md §14); `partners[id][:1]` becomes the first id. A
  missing key is the Python `KeyError`, surfaced as an internal error
  `KeyError: '<id>'`.
- `int(pid)` on a non-number raises the Python message as an internal error
  (`invalid literal for int() with base 10: ...`).
- A non-string token/signature reaching `consteq` is the Python
  `TypeError`, surfaced as an internal error.

## Dependencies added
- none.

## For the integrator
- The three dynamic targets must exist as registered methods on the thread's
  model class: `_sign_token` (a string — `''` when there is no token) and
  `_portal_get_parent_hash_token` (False or a string) of the `mail.thread`
  extension units (mail-mdl-mail_thread* / the portal mail.thread unit), and
  `_mail_get_partners` (the `{record.id: partner recordset}` dict of
  mail/models/models.py, unit mail-mdl-models) travelling as
  `{"<id>": [ids...]}`.
- When the portal `mail.thread` model unit lands, move
  `MAIL_POST_TOKEN_FIELD` to its associated constant (the mail_thread units
  keep class attributes that way, e.g. `mail_thread.rs::MAIL_POST_ACCESS`).
