# base-ir-model
- Crate: odoo_addon_base (`crates/addons/base/src/models/ir_model.rs` + `ir_model/reflect.rs`)
- Source: `odoo/addons/base/models/ir_model.py` L54-566 (module-level helpers, `Base`, `Unknown`, `IrModel`), L1651-1733 (`IrModelInherit`), L2087-2300 (`IrModelConstraint`, `IrModelRelation`)
- Status: partial — the unit is written and green, but its worker was stopped by the plan's usage cap (2026-12-22 07:32) before its own final verification and status file; this file was written by the lead from what is on disk. The worker finalizes it when resumed.
## Ported
- ir_model.rs: the module-level helpers of L54-203 (constants, `ACCESS_ERROR_*` messages, regexes, safe-eval bases), the `Base` and `Unknown` abstract extensions, `IrModel` (fields and methods of L226-566); `defs()`.
- ir_model/reflect.rs: `IrModelInherit`, `IrModelConstraint`, `IrModelRelation`.
## Not ported (todo!() in code)
- (none: `count_todos.py` reports 0 marker in the unit; `_fold_name` is noted in the file as a `ModelMeta` slot the port lacks — the default `'fold'` is used)
## Dropped (no Rust equivalent needed)
- (to be completed by the worker)
## Deviations from the Python behaviour
- (to be completed by the worker)
## Dependencies added
- none
## For the integrator
- The unit's tests use `#[tokio::test]`; the unit crates now carry `tokio` as a dev-dependency and so does `crates/addons/base/Cargo.toml`.
- Verified by the lead: `u.cmd base-ir-model test` → 12 passed; 0 failed, zero warnings (unit crate regenerated on the integrated ORM, commit a18d038c).
