//! Port of `odoo/addons/base/wizard/base_import_language.py` (unit
//! base-res-config).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use odoo_modules::translate_io::{importer::TranslationImporter, TranslationSource};

/// `base.language.import` (a `models.TransientModel`).
pub struct BaseLanguageImport;

impl ModelDef for BaseLanguageImport {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.language.import")
            .transient()
            .description("Language Import")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Language Name").required(true),
            FieldDef::char("code")
                .string("ISO Code")
                .required(true)
                .help("ISO Language and Country code, e.g. en_US"),
            FieldDef::binary("data").string("File").required(true).attachment(false),
            FieldDef::char("filename").string("File Name").required(true),
            FieldDef::boolean("overwrite")
                .string("Overwrite Existing Terms")
                .default(v!(true))
                .help("If you enable this option, existing translations (including custom ones) will be overwritten and replaced by those in this file"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("import_lang", import_lang)]
    }
}

odoo_orm::method! {
    /// `import_lang()` (base_import_language.py:29): create the languages that
    /// do not exist yet and load the uploaded translation files, grouped by
    /// the `overwrite` flag (each group is saved by its own importer).
    async fn import_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let lang = recs.model("res.lang");
        // Python: `tools.groupby(self, operator.itemgetter('overwrite'))` -- the
        // consecutive records sharing the same `overwrite` value
        let mut groups: Vec<(bool, Vec<Records>)> = Vec::new();
        for record in recs.iter() {
            let overwrite = record.get("overwrite").await?.is_truthy();
            match groups.last_mut() {
                Some((key, group)) if *key == overwrite => group.push(record),
                _ => groups.push((overwrite, vec![record])),
            }
        }
        for (overwrite, base_lang_imports) in groups {
            let mut translation_importer =
                TranslationImporter::new(recs.env().cr().clone(), true)?;
            for base_lang_import in &base_lang_imports {
                let code = base_lang_import.get("code").await?.to_string();
                let name = base_lang_import.get("name").await?.to_string();
                // Python: `if not Lang._activate_lang(base_lang_import.code):
                //          Lang._create_lang(base_lang_import.code, lang_name=base_lang_import.name)`
                let Ret::Value(activated) =
                    lang.call("_activate_lang", &[v!(code.as_str())], &Object::new()).await?
                else {
                    return Err(OdooError::internal("res.lang._activate_lang() did not return a value"));
                };
                if !activated.is_truthy() {
                    let create_kwargs = vals! {"lang_name": name};
                    lang.call("_create_lang", &[v!(code.as_str())], &create_kwargs).await?;
                }
                // Python:
                //     try:
                //         with TemporaryFile('wb+') as buf:
                //             buf.write(base_lang_import.data)
                //             fileformat = splitext(base_lang_import.filename)[-1][1:].lower()
                //             translation_importer.load(buf, fileformat, base_lang_import.code)
                //     except Exception as e:
                //         _logger.warning('Could not import the file due to a format
                //             mismatch or it being malformed.')
                //         raise UserError(...)
                // — the buffer is the file content of the port
                // ([`TranslationSource`]); the load errors are the readers'
                // `OdooError`s
                let filename = base_lang_import.get("filename").await?.to_string();
                let fileformat = std::path::Path::new(&filename)
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .unwrap_or_default()
                    .to_lowercase();
                let data = base_lang_import.get("data").await?;
                let bytes = data.as_binary().unwrap_or_default().to_vec();
                let result = translation_importer
                    .load(TranslationSource::bytes(bytes), &fileformat, &code, None, None)
                    .await;
                if let Err(error) = result {
                    log::warn!(
                        "Could not import the file due to a format mismatch or it being malformed."
                    );
                    return Err(OdooError::user(format!(
                        "File \"{filename}\" not imported due to format mismatch or a malformed \
                         file. (Valid formats are .csv, .po)\n\nTechnical Details:\n{error}"
                    )));
                }
            }
            translation_importer.save(overwrite, false).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

/// The model classes of this Python file, for `res_config::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BaseLanguageImport)]
}
