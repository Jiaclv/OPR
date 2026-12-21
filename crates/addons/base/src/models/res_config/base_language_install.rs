//! Port of `odoo/addons/base/wizard/base_language_install.py` (unit
//! base-res-config).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `base.language.install` (a `models.TransientModel`).
pub struct BaseLanguageInstall;

impl ModelDef for BaseLanguageInstall {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.language.install")
            .transient()
            .description("Install Language")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // add a context on the field itself, to be sure even inactive
            // langs are displayed
            FieldDef::many2many("lang_ids", "res.lang", "res_lang_install_rel", "language_wizard_id", "lang_id")
                .string("Languages")
                .required(true)
                .context(vals! {"active_test": false})
                .default("_default_lang_ids"),
            FieldDef::boolean("overwrite")
                .string("Overwrite Existing Terms")
                .default(v!(true))
                .help("If you check this box, your customized translations will be overwritten and replaced by the official ones."),
            FieldDef::many2one("first_lang_id", "res.lang")
                .compute("_compute_first_lang_id")
                .help("Used when the user only selects one language and is given the option to switch to it"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_lang_ids", _default_lang_ids).model(),
            Method::new("_compute_first_lang_id", _compute_first_lang_id),
            Method::new("lang_install", lang_install),
            Method::new("reload", reload),
            Method::new("switch_lang", switch_lang),
        ]
    }
}

odoo_orm::method! {
    /// `_default_lang_ids()` (base_language_install.py:11): display the
    /// selected language when using the 'Update Terms' action from the
    /// language list view.
    #[allow(non_snake_case)]
    async fn _default_lang_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        if context.get("active_model").and_then(Value::as_str) == Some("res.lang") {
            // Python: `self.env.context.get('active_ids') or [self.env.context.get('active_id')]`
            let value = match context.get("active_ids") {
                Some(active_ids) if active_ids.is_truthy() => active_ids.clone(),
                _ => Value::from_vec(vec![context.get("active_id").cloned().unwrap_or(null)]),
            };
            return Ok(Ret::Value(value));
        }
        Ok(Ret::Value(v!(false)))
    }
}

odoo_orm::method! {
    /// `_compute_first_lang_id()` (base_language_install.py:30).
    #[allow(non_snake_case)]
    async fn _compute_first_lang_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.first_lang_id = False`
        for record in recs.iter() {
            record.set("first_lang_id", v!(false)).await?;
        }
        let installers = recs.filtered_field("lang_ids").await?;
        for lang_installer in installers.iter() {
            let lang_ids = lang_installer.recs("lang_ids").await?;
            // Python: `lang_installer.first_lang_id = lang_installer.lang_ids[0]`
            let first = lang_ids.ids().first().cloned().unwrap_or(Id::Db(0));
            lang_installer.set("first_lang_id", first.to_value()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `lang_install()` (base_language_install.py:35): activate the selected
    /// languages, update the translations of the installed modules, and return
    /// the switch-language action when a single language was selected.
    async fn lang_install(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let mods = recs
            .model("ir.module.module")
            .search(&v!([v!(["state", "=", "installed"])]), 0, None, None)
            .await?;
        // Python: `self.lang_ids.active = True`
        let lang_ids = recs.recs("lang_ids").await?;
        lang_ids.set("active", true).await?;
        let codes = Value::from_vec(lang_ids.mapped("code").await?);
        let overwrite = recs.get("overwrite").await?.is_truthy();
        mods.call("_update_translations", &[codes.clone(), Value::from(overwrite)], &Object::new())
            .await?;
        recs.model("ir.module.module")
            .call("_load_non_installed_modules_manifest_terms", &[codes], &Object::new())
            .await?;

        if lang_ids.len() == 1 {
            let view = recs
                .env()
                .ref_("base.language_install_view_form_lang_switch", true)
                .await?
                .ok_or_else(|| {
                    OdooError::internal("No record found for unique ID base.language_install_view_form_lang_switch")
                })?;
            let action = vals! {
                "type": "ir.actions.act_window",
                "res_model": "base.language.install",
                "res_id": recs.id()?.to_value(),
                "view_mode": "form",
                "target": "new",
                "views": Value::from_vec(vec![Value::from_vec(vec![view.id()?.to_value(), v!("form")])]),
            };
            return Ok(Ret::Value(Value::Object(action)));
        }

        // Python: `'context': dict(self.env.context, active_ids=self.ids)`
        let mut context = recs.env().context().clone();
        context.insert(
            "active_ids".into(),
            Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
        );
        let action = vals! {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "context": Value::Object(context),
            "target": "new",
            "params": vals! {
                "message": "The languages that you selected have been successfully installed. Users can choose their favorite language in their preferences.",
                "type": "success",
                "sticky": false,
                "next": v!({"type": "ir.actions.act_window_close"}),
            },
        };
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `reload()` (base_language_install.py:68).
    async fn reload(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "reload",
        })))
    }
}

odoo_orm::method! {
    /// `switch_lang()` (base_language_install.py:74).
    async fn switch_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env.user.lang = self.first_lang_id.code`
        let first_lang_id = recs.recs("first_lang_id").await?;
        let code = first_lang_id.get("code").await?;
        recs.env().user().set("lang", code).await?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "reload_context",
        })))
    }
}

/// The model classes of this Python file, for `res_config::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BaseLanguageInstall)]
}
