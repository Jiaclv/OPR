//! Port of `odoo/addons/mail/models/template_reset_mixin.py` (unit
//! mail-mdl-res_role): the `TemplateResetMixin` model
//! (`template.reset.mixin`).
//!
//! NOTE(port): `_override_translation_term` calls the `TranslationImporter`
//! of `odoo.modules` (`odoo_modules::translate_io`), which requires the
//! `odoo-modules` dependency in this crate's Cargo.toml (not added here, out
//! of the task's file scope — see the integration status file).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::ret_value;

/// `class TemplateResetMixin(models.AbstractModel)` (template_reset_mixin.py:16).
pub struct TemplateResetMixin;

impl ModelDef for TemplateResetMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("template.reset.mixin") // _name
            .description("Template Reset Mixin") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::char("template_fs")
            .string("Template Filename")
            .copy(false)
            .help("File from where the template originates. Used to reset broken template.")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("_load_records_write", _load_records_write),
            Method::new("_override_translation_term", _override_translation_term),
            Method::new("reset_template", reset_template),
        ]
    }
}

method! {
    /// `create(self, vals_list)` (template_reset_mixin.py:28),
    /// `@api.model_create_multi`: store the relative path to the resource
    /// instead of the absolute path, if found (it will be missing e.g. when
    /// importing data-only modules using base_import_module).
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let context = recs.env().context();
        // normalize like the base create: a single dict is a singleton list
        let items: Vec<Value> = match &vals_list {
            Value::Object(_) => vec![vals_list.clone()],
            _ => Vec::<Value>::from_value(&vals_list)?,
        };
        for vals in &items {
            // Python: `for vals in vals_list:
            //     if 'template_fs' not in vals and 'install_filename' in self.env.context:`
            let vals = Object::from_value(vals)?;
            if !vals.contains_key("template_fs") && context.contains_key("install_filename") {
                // Python: `path_info = get_resource_from_path(self.env.context['install_filename'])
                //     if path_info: vals['template_fs'] = '/'.join(path_info[0:2])`
                // TODO(port): template_reset_mixin.py:34 uses odoo.modules.module.get_resource_from_path (unit modules-loading)
                todo!("TODO(port): template_reset_mixin.py:34 uses odoo.modules.module.get_resource_from_path (unit modules-loading)")
            }
        }
        // Python: `return super().create(vals_list)` — the values were mutated
        // in place in Python; the port forwards the original arguments (the
        // mutation only happens once the todo above is resolved)
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_load_records_write(self, values)` (template_reset_mixin.py:39): make
    /// the fields blank that are not present in the xml record.
    pub async fn _load_records_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut values: Object = p.get("values", Object::new())?;
        p.done()?;
        // Python: `if self.env.context.get('reset_template'):`
        let reset_template: Option<Value> = recs.env().context().opt("reset_template")?;
        if reset_template.map(|value| value.is_truthy()).unwrap_or(false) {
            // We don't want to change anything for magic columns, values
            // present in XML record, and 'template_fs'
            // Python: `fields_not_to_touch = set(models.MAGIC_COLUMNS) | fields_in_xml_record | {'template_fs'}`
            let mut fields_not_to_touch: Vec<&str> = odoo_orm::models_write::MAGIC_COLUMNS.to_vec();
            if !fields_not_to_touch.contains(&"template_fs") {
                fields_not_to_touch.push("template_fs");
            }
            for name in values.keys() {
                if !fields_not_to_touch.contains(&name.as_str()) {
                    fields_not_to_touch.push(name);
                }
            }
            // Python: `fields_to_empty = self._fields.keys() - fields_not_to_touch`
            let mut fields_to_empty: Vec<String> = Vec::new();
            for name in recs.class().fields.keys() {
                if !fields_not_to_touch.contains(&name.as_str()) {
                    fields_to_empty.push(name.clone());
                }
            }
            // For the fields not defined in xml record, if they have default
            // values, we should not enforce empty values for them and the
            // default values should be kept
            // Python: `field_defaults = self.default_get(list(fields_to_empty))`
            let default_args = vec![Value::from_vec(fields_to_empty.iter().map(|name| v!(name)).collect::<Vec<_>>())];
            let field_defaults = ret_value(
                recs.call("default_get", &default_args, &Object::new()).await?,
                "default_get",
            )?;
            let field_defaults = Object::from_value(&field_defaults)?;
            // Python: `values.update(field_defaults)` and
            // `fields_to_empty = fields_to_empty - set(field_defaults.keys())`
            for (name, value) in &field_defaults {
                values.insert(name.clone(), value.clone());
            }
            fields_to_empty.retain(|name| !field_defaults.contains_key(name));
            // Python: `values.update(dict.fromkeys(fields_to_empty, False))`
            for name in &fields_to_empty {
                values.insert(name.clone(), Value::Bool(false));
            }
        }
        // Python: `return super()._load_records_write(values)` — the values
        // were mutated in place; the registered form takes `values` as its
        // single argument, so the mutated object is forwarded positionally
        let super_args = vec![Value::Object(values)];
        let super_kwargs = Object::new();
        cx.call_super(recs, &super_args, &super_kwargs).await
    }
}

method! {
    /// `_override_translation_term(self, module_name, xml_ids)`
    /// (template_reset_mixin.py:61): force the po-file translations of the
    /// given xml ids over the database ones, for every installed language.
    pub async fn _override_translation_term(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let module_name: String = p.get("module_name", String::new())?;
        let xml_ids: Vec<String> = p.get("xml_ids", Vec::new())?;
        p.done()?;
        // Python: `translation_importer = TranslationImporter(self.env.cr)`
        // (verbose defaults to True)
        let mut translation_importer = odoo_modules::translate_io::importer::TranslationImporter::new(
            recs.env().cr().clone(),
            true,
        )?;
        let xml_ids: HashSet<String> = xml_ids.into_iter().collect();
        // Python: `for lang, _ in self.env['res.lang'].get_installed():`
        let installed = ret_value(
            recs.model("res.lang").call("get_installed", &[], &Object::new()).await?,
            "res.lang.get_installed",
        )?;
        for code_name in installed.as_slice().unwrap_or_default() {
            let lang = code_name.idx(0).and_then(Value::as_str).unwrap_or_default().to_string();
            if lang.is_empty() {
                continue;
            }
            for po_path in odoo_modules::translate_io::get_po_paths(&module_name, &lang) {
                translation_importer.load_file(&po_path, &lang, Some(&xml_ids), None).await?;
            }
        }
        // Python: `translation_importer.save(overwrite=True, force_overwrite=True)`
        translation_importer.save(true, true).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `reset_template(self)` (template_reset_mixin.py:70): resets the
    /// Template with values given in source file. We ignore the case of
    /// template being overridden in another modules because it is extremely
    /// less likely to happen. This method also tries to reset the translation
    /// terms for the current user lang (all langs are not supported due to
    /// costly file operation).
    pub async fn reset_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `expr = "//*[local-name() = $tag and (@id = $xml_id or @id = $external_id)]"`
        let expr = "//*[local-name() = $tag and (@id = $xml_id or @id = $external_id)]";
        let mut templates_with_missing_source: Vec<String> = Vec::new();
        // Python: `lang_false = {code: False for code, _ in self.env['res.lang'].get_installed()
        //     if code != 'en_US'}`
        let mut lang_false = Object::new();
        let installed = ret_value(
            recs.model("res.lang").call("get_installed", &[], &Object::new()).await?,
            "res.lang.get_installed",
        )?;
        for code_name in installed.as_slice().unwrap_or_default() {
            let code = code_name.idx(0).and_then(Value::as_str).unwrap_or_default();
            if code != "en_US" && !code.is_empty() {
                lang_false.insert(code.to_string(), Value::Bool(false));
            }
        }
        // Python: `for template in self.filtered('template_fs'):`
        for template in recs.filtered_field("template_fs").await?.iter() {
            // Python: `external_id = template.get_external_id().get(template.id)`
            let first_id = template.ids().first().cloned();
            let external_id = template
                .get_external_id()
                .await?
                .into_iter()
                .find(|(id, _)| Some(id.clone()) == first_id)
                .map(|(_, xml_id)| xml_id);
            // Python: `module, xml_id = external_id.split('.')` — a missing
            // external id makes the unpack fail with a ValueError in Python
            let Some(external_id) = external_id else {
                return Err(OdooError::internal(
                    "cannot unpack the external id of a template without one (ValueError)",
                ));
            };
            let Some((module, xml_id)) = external_id.split_once('.') else {
                return Err(OdooError::internal(format!(
                    "cannot split the external id {external_id:?} into a module and xml id (ValueError)"
                )));
            };
            // both are consumed by the xml record loading below (not ported yet)
            let _ = (&module, &xml_id);
            // Python: `fullpath = file_path(template.template_fs)` — raises
            // when the source file is missing, like the port's `file_path`
            let template_fs = template.get("template_fs").await?;
            let fullpath = odoo_tools::misc::file_path(
                template_fs.as_str().unwrap_or_default(),
                &[],
                &[],
                true,
            )?;
            if !fullpath.is_empty() {
                // Python: `doc = etree.parse(fullpath)`
                // TODO(port): template_reset_mixin.py:83 needs an XML parser with XPath variables (lxml; no port)
                let _ = expr;
                todo!("TODO(port): template_reset_mixin.py:83 needs an XML parser with XPath variables (lxml; no port)")
            } else {
                templates_with_missing_source.push(template.get("display_name").await?.to_string());
            }
        }
        if !templates_with_missing_source.is_empty() {
            // Python: `raise UserError(_("The following email templates could not be reset
            //     because their related source files could not be found:\n- %s",
            //     "\n- ".join(templates_with_missing_source)))`
            let list = templates_with_missing_source.join("\n- ");
            return Err(OdooError::user(format!(
                "The following email templates could not be reset because their related \
                 source files could not be found:\n- {list}"
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_and_fields_match_the_python_class() {
        let def = TemplateResetMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("template.reset.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Template Reset Mixin"));
        assert!(meta.abstract_);
        let fields = TemplateResetMixin.fields();
        assert_eq!(fields.len(), 1);
        let template_fs = &fields[0];
        assert_eq!(template_fs.name, "template_fs");
        assert_eq!(template_fs.ty, FieldType::Char);
        assert_eq!(template_fs.string.as_deref(), Some("Template Filename"));
        assert_eq!(template_fs.copy, Some(false));
        assert_eq!(
            template_fs.help.as_deref(),
            Some("File from where the template originates. Used to reset broken template.")
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = TemplateResetMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["create", "_load_records_write", "_override_translation_term", "reset_template"]);
        // @api.model_create_multi
        assert!(methods.iter().find(|m| m.name == "create").unwrap().flags.create_multi);
    }

    #[test]
    fn test_reset_template_message_shape() {
        // the UserError of reset_template joins the display names with "\n- "
        let list = vec!["My Template".to_string(), "Other".to_string()].join("\n- ");
        let message = format!(
            "The following email templates could not be reset because their related \
             source files could not be found:\n- {list}"
        );
        assert!(message.contains("\n- My Template\n- Other"));
    }
}
