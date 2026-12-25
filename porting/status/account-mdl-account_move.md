# account-mdl-account_move
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_move.py L1-78 (module-level content only; `class AccountMove` starts at L81 and belongs to unit account-mdl-account_move_2..7)
- Status: complete

## Ported
- account_move.rs: `_logger` → `LOGGER_NAME` const ("odoo.addons.account.models.account_move"); `MAX_HASH_VERSION = 4` → `pub const MAX_HASH_VERSION: i64`; `PAYMENT_STATE_SELECTION` / `REVIEW_STATE_SELECTION` / `TYPE_REVERSE_MAP` → `pub const &[(&str, &str)]` tables; `TYPE_REVERSE_MAP[move_type]` → `type_reverse_map() -> OdooResult<&'static str>` (KeyError → internal error); `EMPTY = object()` / `BYPASS_LOCK_CHECK = object()` → documented marker functions returning a `Value` (pattern of `web/.../res_users.rs::SKIP_CAPTCHA_LOGIN`); helper `selection_static(pairs) -> SelectionSpec` plus `payment_state_selection()` / `review_state_selection()` so units 2-7 can write `selection=PAYMENT_STATE_SELECTION` (`account_move.py:620`, `:320`) directly; `defs()` returns an empty list (no class in this range).
- Tests: 8 `#[test]`s — `MAX_HASH_VERSION == 4`; both selection tables' exact contents and lengths; the tables as `SelectionSpec::Static`; all 7 `TYPE_REVERSE_MAP` mappings plus the unknown-type `KeyError` behavior; sentinel distinctness (marker equality vs `false`/`null`/each other); `defs()` empty.

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- The module-level `import`s of the Python file — the Rust file imports only what it uses.
- `_logger` as a live `logging.Logger` object: nothing in L1-78 logs; later units of this file log through the `log` crate with target `LOGGER_NAME` (the module path), the port-wide convention (docs/ORM_DESIGN.md §11).

## Deviations from the Python behaviour
- The `object()` sentinels are compared by identity in Python (`context.get(...) is BYPASS_LOCK_CHECK`, `account_move.py:3011`); the port compares marker `Value`s by Python equality (`v!("BYPASS_LOCK_CHECK")`), the established sentinel pattern (`SKIP_CAPTCHA_LOGIN`). Callers must use `EMPTY()` / `BYPASS_LOCK_CHECK()` (not arbitrary strings) on both sides of the comparison.
- `EMPTY` is defined in Python but never used anywhere in the current tree; it is still ported (documented as such) so the module correspondence is complete.
- `TYPE_REVERSE_MAP` is a `const &[(&str, &str)]` plus a lookup function instead of a `HashMap`: it is tiny, iteration order matches the Python literal, and the direct-index usage (`account_move.py:5966`) becomes `type_reverse_map(move_type)?` (KeyError → `OdooError::internal`).

## Dependencies added
- (none)

## For the integrator
- Nothing outside this file. Units account-mdl-account_move_2..7 (`account_move_2.rs` .. `account_move_7.rs`) and `account_move_line.rs` / `company.rs` / `partner.rs` should `use crate::models::account_move::{MAX_HASH_VERSION, BYPASS_LOCK_CHECK, payment_state_selection, ...}` once the crate compiles as a whole (in unit crates, cross-module imports are not available).
## Integration pass (account-integration, 2026-12-23)
- Nothing to change here; the sibling units now re-export this file's constants
  (`PAYMENT_STATE_SELECTION`, `REVIEW_STATE_SELECTION`, `MAX_HASH_VERSION`,
  `LOGGER_NAME`, `type_reverse_map`, `BYPASS_LOCK_CHECK`) instead of their local
  transcriptions.
