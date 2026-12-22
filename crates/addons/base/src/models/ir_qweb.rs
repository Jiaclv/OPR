//! Port of `odoo/addons/base/models/ir_qweb.py` lines 1-1716 (unit
//! base-ir-qweb): the module-level constants and helper classes, and the
//! first part of the `IrQweb` model -- the compilation entry (`_compile`, the
//! expression compiler), the environment preparation and the value helpers.
//!
//! The file is split into submodules of this directory:
//! - [`helpers`] -- the constants and the `QWebError` / `QwebCallParameters` /
//!   `QwebStackFrame` / `QwebContent` / `QwebJSON` helper classes (Python
//!   lines 411-697);
//! - [`pyexpr`] -- `_compile_format`, `_compile_expr_tokens`, `_compile_expr`,
//!   `_compile_bool`, `_compile_to_str` with the python-expression tokenizer
//!   (Python lines 1478-1715);
//! - [`compiler`] -- the `compile_context` dict and its text helpers (Python
//!   lines 1417-1476);
//! - [`engine`] -- the `IrQweb` methods whose `def` sits between lines 699 and
//!   1716.
//!
//! `_directives_eval_order` and the `_compile_directive_*` methods (Python
//! lines 1719-3122) belong to unit base-ir-qweb-2; `render` and
//! `ir_qweb_fields.py` to base-ir-qweb-render.

// The submodules are part of the unit's surface: `base-ir-qweb-2` and the
// render unit consume the constants, the helper classes and the compile
// helpers at integration time.
#[path = "ir_qweb/compiler.rs"]
pub mod compiler;
#[path = "ir_qweb/engine.rs"]
pub mod engine;
#[path = "ir_qweb/helpers.rs"]
pub mod helpers;
#[path = "ir_qweb/pyexpr.rs"]
pub mod pyexpr;

use std::sync::Arc;

use odoo_orm::prelude::{FieldDef, Method, ModelDef, ModelMeta};

/// `ir.qweb` (ir_qweb.py:699, a `models.AbstractModel`): base QWeb rendering
/// engine. To customize `t-field` rendering, subclass `ir.qweb.field` and
/// create new models called `ir.qweb.field.<widget>`.
pub struct IrQweb;

impl ModelDef for IrQweb {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.qweb").abstract_().description("Qweb")
    }

    /// The abstract rendering engine has no stored field.
    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        engine::methods()
    }
}

/// The model classes of this unit file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrQweb)]
}
