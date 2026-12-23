# mail-tls-alias_error
- Crate: odoo_addon_mail
- Source: addons/mail/tools/alias_error.py
- Status: complete

## Ported
- tools/alias_error.rs: `AliasError` (the frozen dataclass as an immutable
  struct with the same `code` / `message` / `is_config_error` public fields,
  `new(code)` carrying the dataclass defaults), the `compare=False` semantics
  of `message`/`is_config_error` as a `PartialEq`/`Hash` on `code` only + 2
  tests (the three positional constructor forms of
  mail/models/models.py:733-741, equality/hashing on the code).

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- The `dataclasses` machinery itself (`field(default=..., compare=False)`,
  `frozen=True`) — expressed as plain struct fields, an immutable-by-convention
  struct and hand-written `PartialEq`/`Hash`.

## Deviations from the Python behaviour
- The Python class is hashable and immutable (`frozen=True`); the Rust struct
  has plain mutable public fields (Rust has no frozen structs) — equality and
  hashing still follow the dataclass (`code` only).
- `AliasError(code, message)` / `AliasError(code, message, True)` constructions
  are struct literals (Rust has no optional positional arguments);
  `AliasError::new(code)` covers the one-argument form.

## Dependencies added
- (none)

## For the integrator
- The generated unit crate `porting/tmp/units/mail-tls-alias_error/src/lib.rs`
  had the nested-module path bug (five `../` inside `pub mod tools`); fixed to
  six `../` in that scratch lib.rs.
- The mail models unit porting `mail/models/models.py` (`_check_alias` around
  line 728) should construct `AliasError { code, message, is_config_error }`
  struct literals and can rely on code-only equality when comparing results.
