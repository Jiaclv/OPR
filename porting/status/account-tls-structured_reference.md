# account-tls-structured_reference
- Crate: crates/addons/account
- Source: addons/account/tools/structured_reference.py
- Status: complete
## Ported
- structured_reference.rs: `sanitize_structured_reference`,
  `format_structured_reference_iso`, `is_valid_structured_reference_iso` /
  `_be` / `_dk` / `_fi` / `_no_se` / `_si` / `_nl`,
  `is_valid_structured_reference` (takes `Option<&str>` for the Python
  `reference or ''`), `is_valid_structured_reference_for_country`
  (the `check_per_country` dict as a `match`), and the local `stdnum` module
  (see Deviations) with `luhn`, `iso7064::mod_97_10` and `iso11649`.
## Not ported (todo!() in code)
- (none)
## Dropped (no Rust equivalent needed)
- the `re` / `itertools` imports — `regex::Regex` (`LazyLock` statics) and
  `chunks(4)` replace them.
## Deviations from the Python behaviour
- **The three `python-stdnum` modules are a local transcription, not a
  dependency**: `stdnum.luhn`, `stdnum.iso7064.mod_97_10` and
  `stdnum.iso11649` are translated into the in-file `pub mod stdnum`
  (algorithms ported from python-stdnum, LGPL-3+ — a translation of the
  algorithm definitions, no crate added).
- The Belgian frame pattern `(\+{3}|\*{3}|)\d{3}/\d{4}/\d{5}\1` ends with a
  backreference that the `regex` crate does not support: the three frames
  (`+++`, `***`, empty) are tried in the Python alternation order with
  `strip_prefix`/`strip_suffix` + a fullmatch of the digits part.
- The `regex` crate has no `fullmatch`: `regex_fullmatch` checks the span
  (the idiom of `odoo_tools::partner_identifier_validation`).
- The `stdnum` compacts (`clean(number, ...)`) keep spaces and hyphens (the
  separators Odoo passes after `sanitize_structured_reference`); letters are
  upper-cased like stdnum's `iso11649.compact` does.
- `\d` in the Rust regexes matches Unicode digits like Python, but the
  `to_digit(10)` conversions only accept ASCII digits, so a reference made of
  non-ASCII Unicode decimals is rejected where Python would accept it
  (pathological input; everything Odoo feeds these functions is ASCII).
## Dependencies added
- none (`regex` is already in the crate's Cargo.toml).
## For the integrator
- **The generated unit crate did not compile as generated**: the generator
  (`make_unit_crates.ps1`, `Unit-Module-Lines`) writes the same `$levels = 5`
  `#[path]` inside the inline `pub mod tools { }` wrapper, but a `#[path]`
  there resolves relative to `src/tools/`, so it needs one more `../`. The
  four `porting/tmp/units/<unit>/src/lib.rs` of this task were hand-fixed
  (5 → 6 `../`); the generator should emit `levels + 1` for the tools wrapper.
- The account model units call
  `crate::tools::structured_reference::is_valid_structured_reference_for_country(..)`
  (e.g. `account.bank.statement.line`, payment references) — signatures are
  `(&str, ..)` / `(Option<&str>, &str)`.
## Verification
- `u.cmd account-tls-structured_reference check` — zero errors, zero warnings.
- `u.cmd account-tls-structured_reference test` — 21 passed, 0 failed (the
  verbatim vectors of account/tests/test_structured_reference.py for every
  country, the docstring examples of `sanitize`/`format`, and the stdnum
  algorithm tests: Luhn classic number, Mod 97-10 check digits, the ISO 11649
  round trip and formatting).
## Integration pass (account-integration, 2026-12-23)
- The module is aggregated by `crate::tools` (`lib.rs` `pub mod tools;`), and
  the euro reference methods of `account_move_4/reference.rs` now call
  `crate::tools::structured_reference::format_structured_reference_iso` (the
  two `python-stdnum` todos there are closed).
