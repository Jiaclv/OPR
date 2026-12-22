//! Port of `odoo/addons/base/wizard/base_export_language.py` (unit
//! base-res-config).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// The pseudo language code selecting an empty translation template
/// (`NEW_LANG_KEY`).
pub const NEW_LANG_KEY: &str = "__new__";

/// `base.language.export` (a `models.TransientModel`).
pub struct BaseLanguageExport;

impl ModelDef for BaseLanguageExport {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.language.export")
            .transient()
            .description("Language Export")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("File Name").readonly(true),
            FieldDef::selection("lang", SelectionSpec::Method("_get_languages"))
                .string("Language")
                .required(true)
                .default(Value::from(NEW_LANG_KEY)),
            FieldDef::selection(
                "format",
                SelectionSpec::Static(vec![
                    ("csv".to_string(), "CSV File".to_string()),
                    ("po".to_string(), "PO File".to_string()),
                    ("tgz".to_string(), "TGZ Archive".to_string()),
                ]),
            )
            .string("File Format")
            .required(true)
            .default(v!("po")),
            FieldDef::selection(
                "export_type",
                SelectionSpec::Static(vec![
                    ("module".to_string(), "Module".to_string()),
                    ("model".to_string(), "Model".to_string()),
                ]),
            )
            .string("Export Type")
            .required(true)
            .default(v!("module")),
            FieldDef::many2many("modules", "ir.module.module", "rel_modules_langexport", "wiz_id", "module_id")
                .string("Apps To Export")
                .domain(DomainSpec::Static(v!([v!(["state", "=", "installed"])]))),
            FieldDef::many2one("model_id", "ir.model")
                .string("Model to Export")
                .domain(DomainSpec::Static(v!([v!(["transient", "=", false])]))),
            FieldDef::char("model_name").string("Model Name").related("model_id.model"),
            FieldDef::char("domain").string("Model Domain").default(v!("[]")),
            FieldDef::binary("data").string("File").readonly(true).attachment(false),
            // choose language or get the file
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("choose".to_string(), "choose".to_string()),
                    ("get".to_string(), "get".to_string()),
                ]),
            )
            .default(v!("choose")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_get_languages", _get_languages).model(), Method::new("act_getfile", act_getfile)]
    }
}

odoo_orm::method! {
    /// `_get_languages()` (base_export_language.py:18): the installed
    /// languages, preceded by the pseudo-entry selecting a new language.
    #[allow(non_snake_case)]
    async fn _get_languages(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let langs = match recs.model("res.lang").call("get_installed", &[], &Object::new()).await? {
            Ret::Value(langs) => langs,
            _ => return Err(OdooError::internal("res.lang.get_installed() did not return a value")),
        };
        // Python: `[(NEW_LANG_KEY, self.env._('New Language (Empty translation template)'))] + langs`
        let mut result = vec![Value::from_vec(vec![
            Value::from(NEW_LANG_KEY),
            v!("New Language (Empty translation template)"),
        ])];
        if let Some(items) = langs.as_slice() {
            result.extend(items.iter().cloned());
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// `trans_export_records(lang, model_name, ids, buf, format, self.env)` /
/// `trans_export(lang, mods, buf, format, self.env)`, followed by
/// `out = is_exported and BinaryBytes(buf.getvalue())`. The translation
/// exporters live in `odoo_modules::translate_io` (unit modules-translate-io),
/// which this crate does not depend on yet; the model branch also evaluates
/// the domain with `ast.literal_eval(self.domain)` and searches the model.
async fn export_file(
    _recs: &Records,
    lang: Option<&str>,
    export_type: &str,
    format: &str,
    mods: &[String],
) -> OdooResult<Value> {
    // the unused parameters are the ones the exporters consume
    let _ = (lang, export_type, format, mods);
    todo!(
        "TODO(port): base_export_language.py:45 uses tools.translate.trans_export(_records) (unit modules-translate-io)"
    )
}

odoo_orm::method! {
    /// `act_getfile()` (base_export_language.py:38): export the translation
    /// file for the selected language / modules / model, store it on the
    /// wizard and reopen the wizard form.
    async fn act_getfile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `lang = self.lang if self.lang != NEW_LANG_KEY else False`
        let lang_value = recs.get("lang").await?;
        let lang = match lang_value.as_str() {
            Some(code) if code != NEW_LANG_KEY => Some(code.to_string()),
            _ => None,
        };
        let export_type = recs.get("export_type").await?.to_string();
        let format = recs.get("format").await?.to_string();
        // Python: `mods = sorted(self.mapped('modules.name')) or ['all']`
        let mut mods: Vec<String> = recs
            .mapped("modules.name")
            .await?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        mods.sort();
        if mods.is_empty() {
            mods.push("all".to_string());
        }

        let out = export_file(recs, lang.as_deref(), &export_type, &format, &mods).await?;

        let filename = match &lang {
            // Python: `filename = tools.translate.get_iso_codes(lang)` -- ported
            // in `odoo_modules::translate` (unit modules-translate-io)
            Some(_) => todo!(
                "TODO(port): base_export_language.py:53 uses tools.translate.get_iso_codes (unit modules-translate-io)"
            ),
            _ if export_type == "model" => recs.get("model_name").await?.to_string().replace('.', "_"),
            _ if mods.len() == 1 => mods[0].clone(),
            _ => "new".to_string(),
        };
        let mut extension = format;
        if lang.is_none() && extension == "po" {
            extension = "pot".to_string();
        }
        let name = format!("{filename}.{extension}");

        let vals = vals! {
            "state": "get",
            "data": out,
            "name": name,
        };
        recs.write(vals).await?;

        // Python: `'name': self.env.ref('base.action_wizard_lang_export').name`
        let action_name = match recs.env().ref_("base.action_wizard_lang_export", true).await? {
            Some(action) => action.get("name").await?,
            None => v!(false),
        };
        let action = vals! {
            "name": action_name,
            "type": "ir.actions.act_window",
            "res_model": "base.language.export",
            "view_mode": "form",
            "res_id": recs.id()?.to_value(),
            "views": Value::from_vec(vec![Value::from_vec(vec![v!(false), v!("form")])]),
            "target": "new",
        };
        Ok(Ret::Value(Value::Object(action)))
    }
}

/// The model classes of this Python file, for `res_config::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BaseLanguageExport)]
}
