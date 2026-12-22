//! Port of `odoo/addons/base/models/ir_actions.py` lines 390-440 (unit
//! base-ir-actions): `IrActionsAct_WindowView`, `IrActionsAct_Window_Close`
//! and `IrActionsAct_Url`, the small subclasses of `ir.actions.actions`.

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{static_selection, union_readable_fields, ACT_URL_READABLE_FIELDS, ACT_WINDOW_CLOSE_READABLE_FIELDS, VIEW_TYPES};

/// `ir.actions.act_window.view`: the specific views of an act_window.
pub struct IrActionsActWindowView;

impl ModelDef for IrActionsActWindowView {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.actions.act_window.view")
            .description("Action Window View")
            .table("ir_act_window_view")
            .rec_name("view_id")
            .order("sequence,id")
            .allow_sudo_commands(false)
        // `_unique_mode_per_action = models.UniqueIndex('(act_window_id,
        // view_mode)')` has no `ModelDef` surface: the ported `ModelDef`
        // carries SQL constraints only (see the status file).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::integer("sequence"),
            FieldDef::many2one("view_id", "ir.ui.view").string("View"),
            FieldDef::selection("view_mode", static_selection(VIEW_TYPES))
                .string("View Type")
                .required(true),
            FieldDef::many2one("act_window_id", "ir.actions.act_window")
                .string("Action")
                .ondelete("cascade")
                .index(IndexSpec::BTreeNotNull),
            FieldDef::boolean("multi").string("On Multiple Doc.").help(
                "If set to true, the action will not be displayed on the right toolbar of a form view.",
            ),
        ]
    }
}

/// `ir.actions.act_window_close`: closes the current window.
pub struct IrActionsActWindowClose;

impl ModelDef for IrActionsActWindowClose {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.actions.actions".to_string()],
            ..ModelMeta::new("ir.actions.act_window_close")
                .description("Action Window Close")
                .table("ir_actions")
                .allow_sudo_commands(false)
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::char("type").default(v!("ir.actions.act_window_close"))]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_readable_fields", act_window_close_get_readable_fields)]
    }
}

method! {
    /// `_get_readable_fields()` (ir_actions.py:416).
    async fn act_window_close_get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(base) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("_get_readable_fields() did not return a value"));
        };
        Ok(Ret::Value(union_readable_fields(base, ACT_WINDOW_CLOSE_READABLE_FIELDS)))
    }
}

/// `ir.actions.act_url`: opens an URL.
pub struct IrActionsActUrl;

impl ModelDef for IrActionsActUrl {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.actions.actions".to_string()],
            ..ModelMeta::new("ir.actions.act_url")
                .description("Action URL")
                .table("ir_act_url")
                .order("name, id")
                .allow_sudo_commands(false)
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("type").default(v!("ir.actions.act_url")),
            FieldDef::text("url").string("Action URL").required(true),
            FieldDef::selection(
                "target",
                static_selection(&[("new", "New Window"), ("self", "This Window"), ("download", "Download")]),
            )
            .string("Action Target")
            .default(v!("new"))
            .required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_readable_fields", act_url_get_readable_fields)]
    }
}

method! {
    /// `_get_readable_fields()` (ir_actions.py:437).
    async fn act_url_get_readable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(base) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("_get_readable_fields() did not return a value"));
        };
        Ok(Ret::Value(union_readable_fields(base, ACT_URL_READABLE_FIELDS)))
    }
}
