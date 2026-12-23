//! Port of `odoo/addons/base/models/ir_qweb.py` lines 3125-3216 (the
//! module-level `render` function) and `ir_qweb_fields.py` (the QWeb field
//! converters, all classes) -- unit base-ir-qweb-render.
//!
//! Three submodules:
//!
//! * [`ir_qweb`] -- `ir_qweb.py` L3125-3216: `render` and its mock sandbox;
//!   registered as the pure `ir.qweb` extension of this unit;
//! * [`interpreter`] -- the rendering engine of the sandbox (Rust has no
//!   `eval`: the mock renders by interpreting the template tree over the
//!   compiled expressions; see the module header);
//! * [`ir_qweb_fields`] -- `ir_qweb_fields.py`: the `ir.qweb.field.*`
//!   converters, plus the `nl2br` / `nl2br_enclose` helpers and
//!   `TIMEDELTA_UNITS`.
//!
//! STATUS: partial -- the remaining gaps are `todo!()` at their call site and
//! listed in `porting/status/base-ir-qweb-render.md` (the loader-carrying
//! mock overrides; the recordset-taking converters).

#[path = "ir_qweb_render/ir_qweb.rs"]
pub mod ir_qweb;
#[path = "ir_qweb_render/interpreter.rs"]
pub mod interpreter;
#[path = "ir_qweb_render/ir_qweb_fields.rs"]
pub mod ir_qweb_fields;

/// The model classes of this unit, in the order of the Python files
/// (`ir_qweb.py`'s pure extension, then `ir_qweb_fields.py`'s converters).
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    let mut defs = ir_qweb::defs();
    defs.extend(ir_qweb_fields::defs());
    defs
}
