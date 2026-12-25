# iap-tls-iap_tools
- Crate: crates/addons/iap
- Source: addons/iap/tools/iap_tools.py
- Status: complete
## Ported
- iap_tools.rs: `DEFAULT_ENDPOINT`, `_MAIL_PROVIDERS` (verbatim, trailing-space
  entries included), `_MAIL_DOMAIN_BLACKLIST` (`_MAIL_PROVIDERS | {'odoo.com'}`,
  a `OnceLock<HashSet>`), `_STATES_FILTER_COUNTRIES_WHITELIST`,
  `mail_prepare_for_domain_search` (returns `Option<String>` where Python
  returns `str | False`), `iap_get_endpoint` (dynamic
  `ir.config_parameter.get_str` through `env.try_model(..).sudo(true).call(..)`),
  `InsufficientCreditError` / `IAPServerError` (structs) and the `IapError`
  enum carrying them, `iap_jsonrpc` and `_iap_jsonrpc` (the JSON-RPC payload
  construction extracted as `jsonrpc_payload`), and `current_test()` /
  `CURRENT_TEST` for `modules.module.current_test`.
## Not ported (todo!() in code)
- (none)
## Dropped (no Rust equivalent needed)
- `import logging` (`_logger`) — the `log` macros with the Python logger name
  as target (`odoo.addons.iap.tools.iap_tools`).
- `import uuid` — the `uuid` crate (`uuid4().hex` → `Uuid::new_v4().simple()`).
- `from odoo import modules, _` — `modules.module.current_test` is the local
  `CURRENT_TEST` (see Deviations); `_()` keeps the English text.
- `from odoo.tools import exception_to_unicode` — `Display` of the error
  (`e.to_string()`), which is what it computes for UTF-8 exceptions.
## Deviations from the Python behaviour
- The network functions are `async fn` (`requests` → `reqwest` 0.12,
  rustls-tls): `iap_jsonrpc`, `_iap_jsonrpc`, `iap_get_endpoint`.
- The Python exception classes have no variant in the port's `OdooError` enum
  and the callers catch them by type, so `iap_jsonrpc` returns
  `Result<Value, IapError>` with `IapError::InsufficientCredit` /
  `IapServer` / `Request` / `User` and the helpers `is_insufficient_credit()`
  / `is_request_exception()` (`IAPServerError` is a `RequestException`
  subclass in Python). `From<IapError> for OdooError` converts for callers in
  `OdooResult` contexts (credit → `user` with the server message, server →
  `internal`, request/user → the wrapped `OdooError`).
- `modules.module.current_test` is the `pub static CURRENT_TEST: AtomicBool`
  of this file + `current_test()`; Python stores the test name, the port only
  the flag (only its truthiness is read).
- `email.casefold()` → `to_lowercase()` in
  `mail_prepare_for_domain_search` (Rust has no casefold; differs only for
  exotic locals like `ß`).
- The elapsed time logged for `iap jsonrpc ... responded in` is measured
  around the whole request (Python's `req.elapsed` stops at the response
  headers), and the request-failure log prints the `reqwest::Error` display
  where Python prints `e.__class__.__name__` (reqwest errors have no class
  name).
- Non-dict / malformed JSON-RPC responses produce `IapError::Request` with a
  message describing the Python error that the same input would raise
  (`KeyError: 'data'`, the `AttributeError` of `.rpartition` on `None`, ...).
## Dependencies added
- none (reqwest, uuid, log, serde_json are already in the unit crate's
  Cargo.toml; odoo-tools's `mail::email_normalize` is used as in the Python
  import).
## For the integrator
- **The generated unit crate did not compile as generated**: the generator
  (`make_unit_crates.ps1`, `Unit-Module-Lines`) writes the same `$levels = 5`
  `#[path]` inside the inline `pub mod tools { }` wrapper, but a `#[path]`
  there resolves relative to `src/tools/`, so it needs one more `../`. The
  four `porting/tmp/units/<unit>/src/lib.rs` of this task were hand-fixed
  (5 → 6 `../`); the generator should emit `levels + 1` for the tools wrapper
  so regeneration keeps working.
- `modules.module.current_test` should eventually move to the port of
  `odoo/modules/module` (`modules-loading` unit); `iap_tools::current_test()`
  / `CURRENT_TEST` are the seam — callers account-side (`_can_commit`,
  `iap_account`) read the same flag.
- Callers catching the exceptions by type must match on `IapError`
  (`Err(IapError::InsufficientCredit(e))`, `err.is_request_exception()`); a
  plain `OdooResult` context converts with `?` (see `From<IapError>`).
## Verification
- `u.cmd iap-tls-iap_tools check` — zero errors, zero warnings.
- `u.cmd iap-tls-iap_tools test` — 8 passed, 0 failed (payload shape, the
  current-test guard of both `raise_user_error` values, the
  `raise_user_error` wrapping over an unreachable loopback URL, the error
  classification, the mail-domain search vectors, the endpoint resolution
  through a `get_str` stub on a null cursor).

## Integration pass (iap-integration, 2026-12-25)
- **No code change in this file**: the integrated crate compiles it as
  `src/tools/iap_tools.rs` under the real `lib.rs` (`pub mod tools;`), so
  the generator `#[path]` hand-fix described above applies only to the
  scratch unit crates.
- The model unit's seams now call into this module through
  `crate::tools::iap_tools::*` (`iap_get_endpoint`, `iap_jsonrpc` with
  `From<IapError> for OdooError`, and `current_test()` for
  `modules.module.current_test`) — the consumers this file's "For the
  integrator" note anticipated.
- `u.cmd iap-integration check`: zero errors, zero warnings.
  `u.cmd iap-integration test`: 15 passed, 0 failed (the 7 of the model
  unit plus the 8 of this file).
