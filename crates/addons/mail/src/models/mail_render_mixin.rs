//! Port of `odoo/addons/mail/models: mail_render_mixin.py (884),
//! mail_scheduled_message.py (291)` (unit mail-mdl-mail_render_mixin).
//!
//! Two Python files, two classes:
//! - `MailRenderMixin` (`mail_render_mixin.py:59`, the `mail.render.mixin`
//!   abstract mixin) — ported in this file (fields, registration, the shared
//!   dynamic-call helpers) and in the submodules [`mixin`] (the ORM / TOOLS /
//!   SECURITY sections), [`render`] (the RENDERING section) and [`tools`]
//!   (the module-level helpers);
//! - `MailScheduledMessage` (`mail_scheduled_message.py:21`,
//!   `mail.scheduled.message`) — [`mail_scheduled_message`].
//!
//! The submodules carry explicit `#[path]` attributes: the unit crate includes
//! this file through a `#[path]` on `mod mail_render_mixin`, which makes
//! implicit submodule resolution look next to the including file instead of
//! next to this one. With the explicit paths both the unit crate and the real
//! crate (`src/models.rs` doing a plain `pub mod mail_render_mixin;`)
//! resolve the same files.
//!
//! Python class attributes with no `ModelMeta` equivalent (kept here for the
//! integrator): `_unrestricted_rendering` (`mail_render_mixin.py:65`, `False`
//! on the mixin, overridden to `True` by `mail.template` — see
//! [`unrestricted_rendering`]) and `_access_domain_heavy = True`
//! (`mail_scheduled_message.py:37`). The `_valid_field_parameter` override
//! (`mail_render_mixin.py:105`, allowing `render_engine` / `render_options`)
//! is folded into `FieldDef::valid_field_parameter` by the ORM port and is not
//! registered — `FieldDef` cannot carry those parameters (see the unit status
//! file).

#[path = "mail_render_mixin/mail_scheduled_message.rs"]
pub mod mail_scheduled_message;
#[path = "mail_render_mixin/mixin.rs"]
pub mod mixin;
#[path = "mail_render_mixin/render.rs"]
pub mod render;
#[path = "mail_render_mixin/tools.rs"]
pub mod tools;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Helpers shared by the submodules: the dynamic-call plumbing (a recordset
// travels through a dynamic call as ids, contract §13).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(super) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`, like Python's `None`/`False` results).
pub(super) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(recs) => rec_ids_value(&recs)
            .map_err(|err| OdooError::internal(format!("{what}: {err}"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
pub(super) fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value), as `browse` input.
pub(super) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(super) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids of a recordset as the list of int `Value`s a `list(recs.ids)`
/// argument carries (an empty recordset stays an empty list).
pub(super) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The legacy domain value of a [`odoo_orm::domains::Domain`]: the shape a
/// search method returns through a dynamic call (`Domain::iter_legacy()`).
pub(super) fn domain_value(domain: &odoo_orm::domains::Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

/// The dict key a dynamic value stands for: results and lang maps are keyed by
/// res_id in Python (an int, `False` or `None`); the port keeps the Python
/// literal as the string key (`"False"` / `"None"` for the falsy forms).
pub(super) fn result_key(value: &Value) -> String {
    match value {
        Value::Str(text) => text.clone(),
        other => other.py_repr(),
    }
}

// ---------------------------------------------------------------------------
// `_unrestricted_rendering` (mail_render_mixin.py:65).
// ---------------------------------------------------------------------------

/// `_unrestricted_rendering` (`mail_render_mixin.py:65`): whether we trust the
/// value on the model for rendering (`False`, the mixin default) or need the
/// "Template Editor" group to render the model fields. Python overrides the
/// class attribute on `mail.template` (`_unrestricted_rendering = True`);
/// `ModelMeta` has no slot for it, so the port encodes the per-class overrides
/// here. INTEGRATION: when a model class gets a place to carry the attribute,
/// move this to it (mail.template's unit reads it through this function).
pub fn unrestricted_rendering(model_name: &str) -> bool {
    // `class MailTemplate(models.Model)` (mail_template.py): `_unrestricted_rendering = True`
    model_name == "mail.template"
}

// ---------------------------------------------------------------------------
// `MailRenderMixin` (mail_render_mixin.py:59).
// ---------------------------------------------------------------------------

/// `class MailRenderMixin(models.AbstractModel)` (mail_render_mixin.py:59):
/// mixin used to render some fields on a model. Add the rendering logic on the
/// model, and use the `_render_template_*` methods to render the fields of the
/// records of ``self.render_model``.
pub struct MailRenderMixin;

impl ModelDef for MailRenderMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.render.mixin") // _name
            .description("Mail Render Mixin") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // language for rendering
            FieldDef::char("lang").string("Language").help(
                "Optional translation language (ISO code) to select when sending out an email. \
                 If not set, the main partner's language will be used. This should usually be a placeholder expression \
                 that provides the appropriate language, e.g. {{ object.partner_id.lang }}.",
            ),
            // rendering context
            FieldDef::char("render_model")
                .string("Rendering Model")
                .compute("_compute_render_model")
                .store(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_render_model", mixin::_compute_render_model),
            // @api.model
            Method::new("_build_expression", mixin::_build_expression).model(),
            // @api.model_create_multi
            Method::new("create", mixin::create).create_multi(),
            Method::new("write", mixin::write),
            Method::new("_update_field_translations", mixin::_update_field_translations),
            Method::new("_replace_local_links", mixin::_replace_local_links),
            // @api.model
            Method::new("_render_encapsulate", mixin::_render_encapsulate).model(),
            // @api.model
            Method::new("_prepend_preview", mixin::_prepend_preview).model(),
            Method::new("_is_restricted", mixin::_is_restricted),
            Method::new("_has_unsafe_expression", mixin::_has_unsafe_expression),
            // @api.model
            Method::new("_has_unsafe_expression_template_qweb", mixin::_has_unsafe_expression_template_qweb).model(),
            // @api.model
            Method::new(
                "_has_unsafe_expression_template_inline_template",
                mixin::_has_unsafe_expression_template_inline_template,
            )
            .model(),
            Method::new("_check_access_right_dynamic_template", mixin::_check_access_right_dynamic_template),
            // RENDERING
            // @api.model
            Method::new("_render_eval_context", render::_render_eval_context).model(),
            // @api.model
            Method::new("_render_template_qweb", render::_render_template_qweb).model(),
            // @api.model
            Method::new("_render_template_qweb_regex", render::_render_template_qweb_regex).model(),
            // @api.model
            Method::new("_render_template_qweb_view", render::_render_template_qweb_view).model(),
            // @api.model
            Method::new("_render_template_inline_template", render::_render_template_inline_template).model(),
            // @api.model
            Method::new(
                "_render_template_inline_template_regex",
                render::_render_template_inline_template_regex,
            )
            .model(),
            // @api.model
            Method::new("_render_template_postprocess", render::_render_template_postprocess).model(),
            // @api.model
            Method::new("_process_scheduled_date", render::_process_scheduled_date).model(),
            // @api.model
            Method::new("_render_template_get_valid_options", render::_render_template_get_valid_options).model(),
            // @api.model
            Method::new("_render_template", render::_render_template).model(),
            Method::new("_render_lang", render::_render_lang),
            Method::new("_classify_per_lang", render::_classify_per_lang),
            Method::new("_render_field", render::_render_field),
        ]
    }
}

/// The classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(MailRenderMixin),
        Arc::new(mail_scheduled_message::MailScheduledMessage),
    ]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_classes() {
        let mixin = MailRenderMixin;
        assert_eq!(mixin.module(), "mail");
        let meta = mixin.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.render.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Mail Render Mixin"));
        assert!(meta.abstract_);

        let scheduled = mail_scheduled_message::MailScheduledMessage.meta();
        assert_eq!(scheduled.name.as_deref(), Some("mail.scheduled.message"));
        assert_eq!(scheduled.description.as_deref(), Some("Scheduled Message"));
        assert!(!scheduled.abstract_);
    }

    #[test]
    fn test_mixin_fields_match_the_python_definitions() {
        let fields = MailRenderMixin.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["lang", "render_model"]);
        let lang = fields.iter().find(|f| f.name == "lang").unwrap();
        assert_eq!(lang.string.as_deref(), Some("Language"));
        assert!(lang.help.as_deref().unwrap_or_default().contains("{{ object.partner_id.lang }}"));
        // render_model: Char("Rendering Model", compute='_compute_render_model', store=False)
        let render_model = fields.iter().find(|f| f.name == "render_model").unwrap();
        assert_eq!(render_model.string.as_deref(), Some("Rendering Model"));
        assert_eq!(render_model.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_render_model"));
        assert_eq!(render_model.store, Some(false));
    }

    #[test]
    fn test_mixin_methods_match_the_python_definitions() {
        let methods = MailRenderMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_render_model",
                "_build_expression",
                "create",
                "write",
                "_update_field_translations",
                "_replace_local_links",
                "_render_encapsulate",
                "_prepend_preview",
                "_is_restricted",
                "_has_unsafe_expression",
                "_has_unsafe_expression_template_qweb",
                "_has_unsafe_expression_template_inline_template",
                "_check_access_right_dynamic_template",
                "_render_eval_context",
                "_render_template_qweb",
                "_render_template_qweb_regex",
                "_render_template_qweb_view",
                "_render_template_inline_template",
                "_render_template_inline_template_regex",
                "_render_template_postprocess",
                "_process_scheduled_date",
                "_render_template_get_valid_options",
                "_render_template",
                "_render_lang",
                "_classify_per_lang",
                "_render_field",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.model on the model-level helpers
        for name in [
            "_build_expression",
            "_render_encapsulate",
            "_prepend_preview",
            "_has_unsafe_expression_template_qweb",
            "_has_unsafe_expression_template_inline_template",
            "_render_eval_context",
            "_render_template_qweb",
            "_render_template_qweb_regex",
            "_render_template_qweb_view",
            "_render_template_inline_template",
            "_render_template_inline_template_regex",
            "_render_template_postprocess",
            "_process_scheduled_date",
            "_render_template_get_valid_options",
            "_render_template",
        ] {
            assert!(flags_of(name).model, "{name} is @api.model");
        }
        // @api.model_create_multi on create
        assert!(flags_of("create").create_multi);
    }

    #[test]
    fn test_unrestricted_rendering_matches_the_python_class_attributes() {
        // the mixin default is False; `mail.template` overrides it to True
        assert!(!unrestricted_rendering("mail.render.mixin"));
        assert!(!unrestricted_rendering("mail.composer.mixin"));
        assert!(unrestricted_rendering("mail.template"));
    }

    #[test]
    fn test_defs_lists_the_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("mail.render.mixin".to_string()),
                Some("mail.scheduled.message".to_string()),
            ]
        );
    }

    #[test]
    fn test_result_key_uses_the_python_literals() {
        assert_eq!(result_key(&v!(42)), "42");
        assert_eq!(result_key(&v!(false)), "False");
        assert_eq!(result_key(&Value::Null), "None");
        assert_eq!(result_key(&v!("en_US")), "en_US");
    }
}
