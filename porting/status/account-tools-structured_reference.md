# account-tools-structured_reference
- Crate: crates/addons/account
- Source: addons/account/tools/structured_reference.py
- Status: complete
## Ported
- structured_reference.rs: all 11 Python functions — `sanitize_structured_reference`,
  `format_structured_reference_iso`, `is_valid_structured_reference_{iso,be,dk,fi,no_se,nl,si}`,
  `is_valid_structured_reference`, `is_valid_structured_reference_for_country` — plus a local
  `stdnum` module (`luhn`, `iso7064::mod_97_10`, `iso11649`) translating the three python-stdnum
  modules the Python file imports.
## Not ported (todo!() in code)
- (none)
## Dropped (no Rust equivalent needed)
- the `re` / `itertools` / `stdnum` imports — replaced by `regex`, `chunks(4)` and the local
  `stdnum` module.
## Deviations from the Python behaviour
- The Belgian frame regex `(\+{3}|\*{3}|)\d{3}/\d{4}/\d{5}\1` uses a backreference that the
  `regex` crate does not support; it is replaced by trying the three frames (`+++`, `***`, empty)
  in the Python alternation order with prefix/suffix stripping. Verified against the Odoo tests
  (incl. the unbalanced `+++...***` case).
- python-stdnum algorithms were verified against the full vector set of
  `account/tests/test_structured_reference.py` with a plain-Python reference implementation
  before porting (all vectors matched, including `RF18000000000539007547034`, 26 chars — so
  `iso11649` intentionally has no upper length limit, like stdnum).
- `stdnum.*` results that Python would produce by raising `ValueError` (non-digits in Luhn,
  non-alphanumeric in Mod 97-10) return `Option::None` instead; the validators treat them as
  invalid, like stdnum's `is_valid` does via its `ValidationError` handling.
- `is_valid_structured_reference(_for_country)` take `Option<&str>` to mirror the Python
  `reference or ''`.
- Non-ASCII "digits" (e.g. Arabic-Indic) are rejected where Python's unicode-aware `\d` +
  `int()` would accept them: the validators only accept ASCII digits (`to_digit(10)`), and
  `iso11649` requires ASCII alphanumerics like stdnum's `[A-Z0-9]` regex.
- This file needs no `Value` machinery, so the mandatory `use odoo::prelude::*;` is kept but
  marked `#[allow(unused_imports)]` (no repo precedent for a prelude-free ported file).
## Dependencies added
- none (regex/odoo-orm already in the crate's Cargo.toml; the python-stdnum replacement is an
  in-file translation, not a dependency).
## For the integrator
- `account.move._get_invoice_reference*` (unit account-mdl-account_move_4) can now call
  `crate::tools::structured_reference::{is_valid_structured_reference,
  is_valid_structured_reference_for_country, format_structured_reference_iso, ...}`.
- If a `python-stdnum` equivalent crate is ever adopted, replace the local `stdnum` module and
  drop this note.
## Integration pass (account-integration, 2026-12-23)
- Superseded by `account-tls-structured_reference.md`; the account_move_4 euro
  reference todos are closed against `crate::tools::structured_reference`.
