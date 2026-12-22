//! Port of `odoo/addons/base/models/res_config.py` (unit base-res-config) --
//! the `res.config` / `res.config.settings` configuration machinery -- plus the
//! base settings wizards, one submodule per Python file under `res_config/`:
//! `wizard/base_language_install.py`, `wizard/base_import_language.py`,
//! `wizard/base_export_language.py` and `wizard/wizard_ir_model_menu_create.py`.
//!
//! STATUS: partial -- the gaps (`TranslationImporter`, `trans_export`, the
//! settings-specific field attributes) are `todo!()` at their call site and
//! listed in `porting/status/base-res-config.md`.

#[path = "res_config/base_language_install.rs"]
pub mod base_language_install;
#[path = "res_config/base_import_language.rs"]
pub mod base_import_language;
#[path = "res_config/base_export_language.rs"]
pub mod base_export_language;
#[path = "res_config/wizard_ir_model_menu_create.rs"]
pub mod wizard_ir_model_menu_create;

use std::sync::{Arc, LazyLock};

use regex::Regex;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, FieldType, MethodSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// ResConfig (`res.config`, res_config.py:12)
// ---------------------------------------------------------------------------

/// `res.config` (a `models.TransientModel`): base classes for new-style
/// configuration items.
///
/// Configuration items should inherit from this class, implement the execute
/// method (and optionally the cancel one) and have their view inherit from the
/// related res_config_view_base view.
pub struct ResConfig;

impl ModelDef for ResConfig {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.config").transient().description("Config")
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("start", start),
            Method::new("next", next),
            Method::new("execute", res_config_execute),
            Method::new("cancel", res_config_cancel),
            Method::new("action_next", action_next),
            Method::new("action_skip", action_skip),
            Method::new("action_cancel", action_cancel),
        ]
    }
}

odoo_orm::method! {
    /// `start()` (res_config.py:22).
    async fn start(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("next", &[], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `next()` (res_config.py:26): reload the settings page.
    async fn next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "reload",
        })))
    }
}

odoo_orm::method! {
    /// `execute()` (res_config.py:35): method called when the user clicks on
    /// the ``Next`` button.
    ///
    /// Execute *must* be overloaded unless ``action_next`` is overloaded
    /// (which is something you generally don't need to do).
    ///
    /// If ``execute`` returns an action dictionary, that action is executed
    /// rather than just going to the next configuration item.
    async fn res_config_execute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `raise NotImplementedError('Configuration items need to implement execute')`
        let _ = recs;
        Err(OdooError::internal("Configuration items need to implement execute"))
    }
}

odoo_orm::method! {
    /// `cancel()` (res_config.py:47): method called when the user click on the
    /// ``Skip`` button. The default implementation is a NOOP.
    async fn res_config_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `action_next()` (res_config.py:61): action handler for the ``next``
    /// event -- `self.execute() or self.next()`.
    async fn action_next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let executed = recs.call("execute", &[], &Object::new()).await?;
        if ret_is_truthy(&executed) {
            return Ok(executed);
        }
        recs.call("next", &[], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `action_skip()` (res_config.py:72): action handler for the ``skip``
    /// event -- `self.cancel() or self.next()`.
    async fn action_skip(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cancelled = recs.call("cancel", &[], &Object::new()).await?;
        if ret_is_truthy(&cancelled) {
            return Ok(cancelled);
        }
        recs.call("next", &[], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `action_cancel()` (res_config.py:83): action handler for the ``cancel``
    /// event -- `self.cancel() or self.next()`.
    async fn action_cancel(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let cancelled = recs.call("cancel", &[], &Object::new()).await?;
        if ret_is_truthy(&cancelled) {
            return Ok(cancelled);
        }
        recs.call("next", &[], &Object::new()).await
    }
}

/// Python's truthiness of a method result (`result or other`).
fn ret_is_truthy(ret: &Ret) -> bool {
    match ret {
        Ret::None => false,
        Ret::Value(value) => value.is_truthy(),
        Ret::Records(records) => !records.is_empty(),
    }
}

// ---------------------------------------------------------------------------
// ResConfigSettings (`res.config.settings`, res_config.py:98)
// ---------------------------------------------------------------------------

/// `res.config.settings` (a `models.TransientModel`): base configuration
/// wizard for application settings. It provides support for setting default
/// values, assigning groups to employee users, and installing modules.
///
/// The method ``execute`` provides some support based on a naming convention:
///
/// - for a field like 'default_XXX', ``execute`` sets the (global) default
///   value of the field 'XXX' in the model named by ``default_model``;
/// - for a boolean or selection field like 'group_XXX', ``execute``
///   adds/removes 'implied_group' to/from the implied groups of 'group'
///   (by default the group Employee, given by xml ids, comma-separated);
/// - for a boolean or selection field like 'module_XXX', ``execute`` triggers
///   the immediate installation of the module named 'XXX' when truthy;
/// - for a field with no specific prefix but an attribute 'config_parameter',
///   ``execute`` saves its value in an ir.config_parameter;
/// - for the other fields, the method ``execute`` invokes `set_values`.
///
/// The method ``default_get`` retrieves values that reflect the current status
/// of those fields, and invokes every `get_values` override.
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.config.settings")
            .transient()
            .description("Config Settings")
    }

    fn fields(&self) -> Vec<FieldDef> {
        // The settings fields are declared by the other addons (`default_foo`,
        // `group_bar`, `module_baz`, `config_qux`...); `base` declares none.
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_valid_field_parameter", _valid_field_parameter),
            Method::new("copy", copy),
            Method::new("_install_modules", _install_modules).model(),
            Method::new("_get_classified_fields", _get_classified_fields).model(),
            Method::new("get_values", get_values).model(),
            Method::new("default_get", default_get).model(),
            Method::new("set_values", set_values),
            Method::new("execute", execute_settings),
            Method::new("cancel", cancel_settings),
            Method::new("_compute_display_name", _compute_display_name),
            Method::new("get_option_path", get_option_path).model(),
            Method::new("get_option_name", get_option_name).model(),
            Method::new("get_config_warning", get_config_warning).model(),
            Method::new("create", create_settings).create_multi(),
            Method::new("action_open_template_user", action_open_template_user),
        ]
    }
}

odoo_orm::method! {
    /// `_valid_field_parameter(field, name)` (res_config.py:151): the
    /// settings-specific field parameters. Deviation (contract §13): a `Field`
    /// object cannot travel through a call, the port passes the field's Python
    /// type name as ``field``; the base check is the registry-time
    /// `FieldDef::valid_field_parameter` (the composition registers no
    /// `_valid_field_parameter` chain), so there is no `super()` to call.
    #[allow(non_snake_case)]
    async fn _valid_field_parameter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let _ = recs;
        let valid = name == "default_model"
            || name == "config_parameter"
            || (field == "boolean" || field == "selection") && (name == "group" || name == "implied_group");
        Ok(Ret::Value(Value::from(valid)))
    }
}

odoo_orm::method! {
    /// `copy(default=None)` (res_config.py:158).
    async fn copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let _ = (recs, default);
        Err(OdooError::user("Cannot duplicate configuration!"))
    }
}

/// `_install_modules(modules)` (res_config.py:162): install the requested
/// modules.
///
/// :param modules: a recordset of ir.module.module records
/// :return: the next action to execute
async fn install_modules(_recs: &Records, modules: &Records) -> OdooResult<Option<Value>> {
    let mut result: Option<Value> = None;

    let to_install_modules = modules
        .filtered(|module| {
            Box::pin(async move { Ok(module.get("state").await?.as_str() == Some("uninstalled")) })
        })
        .await?;
    if !to_install_modules.is_empty() {
        result = match to_install_modules.call("button_immediate_install", &[], &Object::new()).await? {
            Ret::Value(value) => Some(value),
            Ret::None => None,
            // contract §14: a recordset result travels as ids
            Ret::Records(records) => Some(Value::from_vec(
                records.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
            )),
        };
    }

    Ok(result)
}

odoo_orm::method! {
    /// `_install_modules(modules)` (res_config.py:162) -- the registered form;
    /// `modules` travels as ids (contract §14).
    #[allow(non_snake_case)]
    async fn _install_modules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let module_ids: Vec<i64> = p.get("modules", Vec::new())?;
        p.done()?;
        let modules = recs.model("ir.module.module").browse(module_ids);
        match install_modules(recs, &modules).await? {
            Some(value) => Ok(Ret::Value(value)),
            None => Ok(Ret::None),
        }
    }
}

/// The settings-specific parameters of a field of a settings model (Python:
/// the `default_model`, `config_parameter`, `group` and `implied_group`
/// attributes accepted by `_valid_field_parameter`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ConfigFieldAttrs {
    /// `default_model`: the model a `default_XXX` field sets the default of.
    pub default_model: Option<String>,
    /// `config_parameter`: the ir.config_parameter key of the field.
    pub config_parameter: Option<String>,
    /// `group`: the comma-separated group xml ids the `group_XXX` field
    /// applies to (Python default: `base.group_user`).
    pub group: Option<String>,
    /// `implied_group`: the group xml id a `group_XXX` field adds/removes.
    pub implied_group: Option<String>,
}

/// Python reads the attributes off the field object (`field.default_model`,
/// `field.config_parameter`, `field.group`, `field.implied_group`). The port's
/// `FieldDef` has no slot for these settings-specific parameters yet (they
/// would need an extension of `orm/fields.py`), so every field is treated as
/// not carrying them -- exactly like Python's `hasattr` being false. When the
/// ORM grows a slot for model-specific parameters, this is the only function
/// to change (see the status file).
fn config_field_attrs(_field: &FieldDef) -> ConfigFieldAttrs {
    ConfigFieldAttrs::default()
}

/// The category `_get_classified_fields` puts a field in (one entry of its
/// result dict).
#[derive(Clone, Debug, PartialEq)]
enum ClassifiedField {
    /// `('default_foo', 'model', 'foo')`.
    Default { name: String, default_model: String, field: String },
    /// `('group_bar', [group xml ids], implied group xml id)`.
    Group { name: String, group_xmlids: Vec<String>, implied_group: String },
    /// `('module_baz', 'baz')`.
    Module { name: String, module_name: String },
    /// `('config_qux', 'my.parameter')`.
    Config { name: String, config_parameter: String },
    /// `'other_field'`.
    Other(String),
}

/// The classification rules of `_get_classified_fields` (res_config.py:202-225)
/// for one field: the prefix decides the category, the type and the
/// settings-specific attributes are validated exactly like the Python does
/// (including the exception messages).
fn classify_field(name: &str, field: &FieldDef, attrs: &ConfigFieldAttrs) -> OdooResult<ClassifiedField> {
    let type_name = field.ty.python_name();
    if let Some(field) = name.strip_prefix("default_") {
        let Some(default_model) = &attrs.default_model else {
            return Err(OdooError::internal(format!(
                "Field {} without attribute 'default_model'",
                field_display(name),
            )));
        };
        return Ok(ClassifiedField::Default {
            name: name.to_string(),
            default_model: default_model.clone(),
            field: field.to_string(),
        });
    }
    if let Some(_field) = name.strip_prefix("group_") {
        if type_name != "boolean" && type_name != "selection" {
            return Err(OdooError::internal(format!(
                "Field {} must have type 'boolean' or 'selection'",
                field_display(name),
            )));
        }
        let Some(implied_group) = &attrs.implied_group else {
            return Err(OdooError::internal(format!(
                "Field {} without attribute 'implied_group'",
                field_display(name),
            )));
        };
        // Python: `getattr(field, 'group', 'base.group_user').split(',')`
        let group_xmlids = attrs
            .group
            .clone()
            .unwrap_or_else(|| "base.group_user".to_string())
            .split(',')
            .map(str::to_string)
            .collect();
        return Ok(ClassifiedField::Group {
            name: name.to_string(),
            group_xmlids,
            implied_group: implied_group.clone(),
        });
    }
    if let Some(module_name) = name.strip_prefix("module_") {
        if type_name != "boolean" && type_name != "selection" {
            return Err(OdooError::internal(format!(
                "Field {} must have type 'boolean' or 'selection'",
                field_display(name),
            )));
        }
        return Ok(ClassifiedField::Module {
            name: name.to_string(),
            module_name: module_name.to_string(),
        });
    }
    // Python: `elif hasattr(field, 'config_parameter') and field.config_parameter:`
    if let Some(config_parameter) = attrs.config_parameter.as_deref().filter(|p| !p.is_empty()) {
        if !matches!(
            type_name,
            "boolean" | "integer" | "float" | "char" | "selection" | "many2one" | "datetime"
        ) {
            return Err(OdooError::internal(format!(
                "Field {} must have type 'boolean', 'integer', 'float', 'char', 'selection', 'many2one' or 'datetime'",
                field_display(name),
            )));
        }
        return Ok(ClassifiedField::Config {
            name: name.to_string(),
            config_parameter: config_parameter.to_string(),
        });
    }
    Ok(ClassifiedField::Other(name.to_string()))
}

/// The field shown in the classification error messages (Python formats the
/// field object, whose repr is `model.field`).
fn field_display(name: &str) -> String {
    format!("res.config.settings.{name}")
}

/// The classified fields of a settings model -- the Python result dict
/// `{'default': ..., 'group': ..., 'module': ..., 'config': ..., 'other': ...}`
/// with the groups and modules kept as recordsets for the internal callers.
#[derive(Debug)]
struct ClassifiedFields {
    /// `(field name, default_model, field on the model)`.
    defaults: Vec<(String, String, String)>,
    /// `(field name, groups recordset, implied group recordset)`.
    groups: Vec<(String, Records, Records)>,
    /// the `ir.module.module` records of the `module_XXX` fields.
    modules: Records,
    /// `(field name, ir.config_parameter key)`.
    configs: Vec<(String, String)>,
    /// the field names without a specific prefix.
    others: Vec<String>,
}

impl ClassifiedFields {
    /// The Python result dict, with the recordsets as ids (contract §14:
    /// records cannot travel inside a `Value`).
    fn to_value(&self) -> OdooResult<Value> {
        let groups = self
            .groups
            .iter()
            .map(|(name, groups, implied)| {
                Ok(Value::from_vec(vec![
                    Value::from(name.as_str()),
                    Value::from_vec(groups.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>()),
                    implied.id()?.to_value(),
                ]))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Value::Object(vals! {
            "default": Value::from_vec(
                self.defaults
                    .iter()
                    .map(|(name, model, field)| {
                        Value::Tuple(vec![
                            Value::from(name.as_str()),
                            Value::from(model.as_str()),
                            Value::from(field.as_str()),
                        ])
                    })
                    .collect::<Vec<_>>(),
            ),
            "group": Value::from_vec(groups),
            "module": Value::from_vec(
                self.modules.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
            ),
            "config": Value::from_vec(
                self.configs
                    .iter()
                    .map(|(name, parameter)| {
                        Value::Tuple(vec![Value::from(name.as_str()), Value::from(parameter.as_str())])
                    })
                    .collect::<Vec<_>>(),
            ),
            "other": Value::from_vec(
                self.others.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>(),
            ),
        }))
    }
}

/// The local `ref(xml_id)` of `_get_classified_fields` (res_config.py:193):
/// browse the record an xml id points to, without the existence check of
/// `env.ref` -- a deleted record browses to an empty recordset, as in Python.
async fn ref_record(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    let result = recs
        .model("ir.model.data")
        .call("_xmlid_to_res_model_res_id", &[v!(xml_id)], &Object::new())
        .await?;
    let Ret::Value(value) = result else {
        return Err(OdooError::internal(
            "ir.model.data._xmlid_to_res_model_res_id() did not return a value",
        ));
    };
    let Some(parts) = value.as_slice() else {
        return Err(OdooError::internal(
            "ir.model.data._xmlid_to_res_model_res_id() did not return a pair",
        ));
    };
    let res_model = parts.first().and_then(Value::as_str).unwrap_or_default().to_string();
    let res_id = parts.get(1).and_then(Value::to_i64).unwrap_or(0);
    let ids = if res_id != 0 { vec![Id::Db(res_id)] } else { Vec::new() };
    Ok(recs.model(&res_model).browse(ids))
}

/// `_get_classified_fields(fnames)` (res_config.py:177): return a dictionary
/// with the fields classified by category:
///
/// ```python
/// {   'default': [('default_foo', 'model', 'foo'), ...],
///     'group':   [('group_bar', [browse_group], browse_implied_group), ...],
///     'module':  [('module_baz', browse_module), ...],
///     'config':  [('config_qux', 'my.parameter'), ...],
///     'other':   ['other_field', ...],
/// }
/// ```
async fn get_classified_fields(recs: &Records, fnames: Option<&[String]>) -> OdooResult<ClassifiedFields> {
    let fnames: Vec<String> = match fnames {
        Some(fnames) => fnames.to_vec(),
        // Python: `fnames = self._fields.keys()`
        None => recs.class().fields.keys().cloned().collect(),
    };

    let mut defaults = Vec::new();
    let mut groups = Vec::new();
    let mut configs = Vec::new();
    let mut others = Vec::new();
    let mut modules = recs.model("ir.module.module");
    for name in &fnames {
        let field = recs.class().get_field(name)?;
        match classify_field(name, field, &config_field_attrs(field))? {
            ClassifiedField::Default { name, default_model, field } => {
                defaults.push((name, default_model, field));
            }
            ClassifiedField::Group { name, group_xmlids, implied_group } => {
                // Python: `Groups.concat(ref(it) for it in field_group_xmlids)`
                let mut field_groups = recs.model("res.groups");
                for xml_id in &group_xmlids {
                    let group = ref_record(recs, xml_id).await?;
                    field_groups = field_groups.concat_one(&group)?;
                }
                let implied = ref_record(recs, &implied_group).await?;
                groups.push((name, field_groups, implied));
            }
            ClassifiedField::Module { module_name, .. } => {
                // Python: `modules += IrModule._get(name[7:])`
                let module = match recs
                    .model("ir.module.module")
                    .call("_get", &[v!(module_name)], &Object::new())
                    .await?
                {
                    Ret::Records(module) => module,
                    _ => {
                        return Err(OdooError::internal(
                            "ir.module.module._get() did not return a recordset",
                        ))
                    }
                };
                modules = modules.concat_one(&module)?;
            }
            ClassifiedField::Config { name, config_parameter } => {
                configs.push((name, config_parameter));
            }
            ClassifiedField::Other(name) => {
                others.push(name);
            }
        }
    }

    Ok(ClassifiedFields { defaults, groups, modules, configs, others })
}

odoo_orm::method! {
    /// `_get_classified_fields(fnames=None)` (res_config.py:177) -- the
    /// registered form. Deviation (contract §14): the recordsets travel as
    /// ids -- `module` is the list of `ir.module.module` ids and each `group`
    /// entry is `[name, [group ids], implied id]`.
    #[allow(non_snake_case)]
    async fn _get_classified_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        let classified = get_classified_fields(recs, fnames.as_deref()).await?;
        Ok(Ret::Value(classified.to_value()?))
    }
}

odoo_orm::method! {
    /// `get_values()` (res_config.py:230): return values for the fields other
    /// than `default`, `group` and `module`.
    #[allow(non_snake_case)]
    async fn get_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// `default_get(fields)` (res_config.py:237): retrieve the values that
    /// reflect the current status of the fields like 'default_XXX',
    /// 'group_XXX', 'module_XXX' and config_XXX.
    #[allow(non_snake_case)]
    async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let Ret::Value(super_result) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("default_get() did not return a dict"));
        };
        let Value::Object(mut res) = super_result else {
            return Err(OdooError::internal("default_get() did not return a dict"));
        };
        if fields.is_empty() {
            return Ok(Ret::Value(Value::Object(res)));
        }

        recs.call("check_access", &[v!("read")], &Object::new()).await?;
        let ir_default = recs.model("ir.default");
        let ir_config_parameter = recs.model("ir.config_parameter").sudo(true);
        let classified = get_classified_fields(recs, Some(&fields)).await?;

        // defaults: take the corresponding default value they set
        for (name, model, field) in &classified.defaults {
            let value = match ir_default.call("_get", &[v!(model), v!(field)], &Object::new()).await? {
                Ret::Value(value) => value,
                _ => return Err(OdooError::internal("ir.default._get() did not return a value")),
            };
            if !value.is_null() {
                res.insert(name.clone(), value);
            }
        }

        // groups: which groups are implied by the group Employee
        for (name, groups, implied_group) in &classified.groups {
            let implied_id = implied_group.id()?;
            // Python: `all(implied_group in group.all_implied_ids for group in groups)`
            let mut all = true;
            for group in groups.iter() {
                let implied_ids = group.get("all_implied_ids").await?;
                let contained = match implied_id {
                    Id::Db(db_id) => implied_ids.to_ids().map(|ids| ids.contains(&db_id)).unwrap_or(false),
                    Id::New(_) => false,
                };
                if !contained {
                    all = false;
                    break;
                }
            }
            let mut value = Value::from(all);
            // Python: `str(int(res[name]))` -- True, False -> '1', '0'
            if recs.class().get_field(name)?.ty == FieldType::Selection {
                value = Value::from(if all { "1" } else { "0" });
            }
            res.insert(name.clone(), value);
        }

        // modules: which modules are installed/to install
        for module in classified.modules.iter() {
            let module_name = module.get("name").await?.to_string();
            let state = module.get("state").await?.to_string();
            let installed = matches!(state.as_str(), "installed" | "to install" | "to upgrade");
            res.insert(format!("module_{module_name}"), Value::from(installed));
        }

        // config: get & convert stored ir.config_parameter (or default)
        for (name, icp) in &classified.configs {
            let field = recs.class().get_field(name)?;
            let default = field_default_value(field, recs).await?;
            let value = match field.ty.python_name() {
                "char" | "datetime" | "selection" => {
                    icp_get(&ir_config_parameter, "get_str", icp, default.unwrap_or_else(|| v!(false)))
                        .await?
                }
                "integer" => {
                    icp_get(&ir_config_parameter, "get_int", icp, default.unwrap_or_else(|| v!(0))).await?
                }
                "many2one" => {
                    let value = icp_get(&ir_config_parameter, "get_int", icp, default.unwrap_or_else(|| v!(0)))
                        .await?;
                    // Python: `if isinstance(value, models.BaseModel): value = value.id`
                    // -- get_int returns an id here; a deleted record must not
                    // block the settings screen, so `browse(value).exists().id`
                    let id = value.to_i64().unwrap_or(0);
                    let comodel = field.comodel().unwrap_or_default().to_string();
                    let ids = if id != 0 { vec![Id::Db(id)] } else { Vec::new() };
                    let record = recs.model(&comodel).browse(ids).exists().await?;
                    if record.is_empty() {
                        v!(false)
                    } else {
                        Value::Int(record.ids()[0].as_i64().unwrap_or(0))
                    }
                }
                "float" => {
                    icp_get(&ir_config_parameter, "get_float", icp, default.unwrap_or_else(|| v!(0.0)))
                        .await?
                }
                "boolean" => {
                    icp_get(&ir_config_parameter, "get_bool", icp, default.unwrap_or_else(|| v!(false)))
                        .await?
                }
                other => return Err(OdooError::internal(format!("Invalid field type: {other}"))),
            };
            res.insert(name.clone(), value);
        }

        match recs.call("get_values", &[], &Object::new()).await? {
            Ret::Value(Value::Object(values)) => {
                for (name, value) in values {
                    res.insert(name, value);
                }
            }
            Ret::None => {}
            _ => return Err(OdooError::internal("get_values() did not return a dict")),
        }

        Ok(Ret::Value(Value::Object(res)))
    }
}

/// `field.default(self)` when the field has a default, `None` otherwise
/// (res_config.py:268 -- `field.default(self) if field.default else False`).
async fn field_default_value(field: &FieldDef, recs: &Records) -> OdooResult<Option<Value>> {
    match &field.default {
        None => Ok(None),
        Some(MethodSpec::Static(value)) => Ok(Some(value.clone())),
        Some(MethodSpec::Name(name)) => match recs.call(name, &[], &Object::new()).await? {
            Ret::Value(value) => Ok(Some(value)),
            Ret::None => Ok(Some(null)),
            Ret::Records(_) => {
                Err(OdooError::internal(format!("default method {name:?} did not return a value")))
            }
        },
        Some(MethodSpec::Default(func)) => Ok(Some(func(recs).await?)),
        Some(MethodSpec::Closure(_)) => todo!(
            "TODO(port): res_config.py:268 default closures need ClosureFn evaluation (unit orm-fields-1)"
        ),
    }
}

/// `IrConfigParameter.get_str(icp, default)` and friends -- the value of an
/// ir.config_parameter, read through the (sudoed) recordset bound in
/// `default_get`.
async fn icp_get(
    ir_config_parameter: &Records,
    getter: &str,
    key: &str,
    default: Value,
) -> OdooResult<Value> {
    match ir_config_parameter
        .call(getter, &[v!(key), default], &Object::new())
        .await?
    {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!(
            "ir.config_parameter.{getter}() did not return a value"
        ))),
    }
}

odoo_orm::method! {
    /// `set_values()` (res_config.py:290): set values for the fields other
    /// than `default`, `group` and `module`.
    #[allow(non_snake_case)]
    async fn set_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self = self.with_context(active_test=False)`
        let recs = recs.with_context(vals! {"active_test": false});
        let classified = get_classified_fields(&recs, None).await?;
        // Python: `current_settings = self.default_get(list(self.fields_get()))`
        let descriptions = recs.fields_get(None, None).await?;
        let names: Vec<String> = descriptions.keys().cloned().collect();
        let current_settings = match recs
            .call(
                "default_get",
                &[Value::from_vec(names.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>())],
                &Object::new(),
            )
            .await?
        {
            Ret::Value(Value::Object(current)) => current,
            _ => return Err(OdooError::internal("default_get() did not return a dict")),
        };

        // default values fields
        let ir_default = recs.model("ir.default").sudo(true);
        for (name, model, field) in &classified.defaults {
            // Python: `value = self[name]` -- `.id` for a many2one, `.ids` for
            // the other relational fields; the port's `get` already returns
            // the ids in those shapes (contract §6)
            let value = recs.get(name).await?;
            let changed = match current_settings.get(name) {
                Some(current) => !value.py_eq(current),
                None => true,
            };
            if changed {
                ir_default.call("set", &[v!(model), v!(field), value], &Object::new()).await?;
            }
        }

        // group fields: modify group / implied groups
        // Python: `sorted(classified['group'], key=lambda k: self[k[0]])`
        let mut sorted_groups: Vec<(Value, (String, Records, Records))> = Vec::new();
        for (name, groups, implied) in classified.groups {
            let key = recs.get(&name).await?;
            sorted_groups.push((key, (name, groups, implied)));
        }
        sorted_groups.sort_by(|a, b| a.0.py_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, (name, groups, implied_group)) in sorted_groups {
            let groups = groups.sudo(true);
            let implied_group = implied_group.sudo(true);
            let value = recs.get(&name).await?;
            let current = current_settings
                .get(&name)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {name:?}")))?;
            if value.py_eq(current) {
                continue;
            }
            // Python: `if int(self[name]): groups._apply_group(implied_group)
            //          else: groups._remove_group(implied_group)`
            if value.to_i64().map(|int_value| int_value != 0).unwrap_or(false) {
                call_with_ids(&groups, "_apply_group", &implied_group).await?;
            } else {
                call_with_ids(&groups, "_remove_group", &implied_group).await?;
            }
        }

        // config fields: store ir.config_parameters
        let ir_config_parameter = recs.model("ir.config_parameter").sudo(true);
        for (name, icp) in &classified.configs {
            let field = recs.class().get_field(name)?;
            let value = recs.get(name).await?;
            match field.ty.python_name() {
                "char" | "datetime" | "selection" => {
                    // logically set the config as undefined when the value is
                    // False; storing developer keys as ir.config_parameter may
                    // lead to nasty bugs when users leave spaces around them
                    let value = if matches!(value, Value::Bool(false)) {
                        null
                    } else {
                        Value::from(value.to_string().trim().to_string())
                    };
                    ir_config_parameter.call("set_str", &[v!(icp), value], &Object::new()).await?;
                }
                "integer" => {
                    ir_config_parameter.call("set_int", &[v!(icp), value], &Object::new()).await?;
                }
                "many2one" => {
                    // Python: `value = value.id or None`
                    let id = value.to_i64().unwrap_or(0);
                    let value = if id != 0 { Value::Int(id) } else { null };
                    ir_config_parameter.call("set_int", &[v!(icp), value], &Object::new()).await?;
                }
                "float" => {
                    ir_config_parameter.call("set_float", &[v!(icp), value], &Object::new()).await?;
                }
                "boolean" => {
                    ir_config_parameter.call("set_bool", &[v!(icp), value], &Object::new()).await?;
                }
                other => return Err(OdooError::internal(format!("Invalid field type: {other}"))),
            }
        }

        Ok(Ret::None)
    }
}

/// `groups._apply_group(implied_group)` / `groups._remove_group(implied_group)`:
/// the recordset argument travels as ids (contract §14).
async fn call_with_ids(recs: &Records, method: &str, argument: &Records) -> OdooResult<Ret> {
    let ids = Value::from_vec(argument.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
    recs.call(method, &[ids], &Object::new()).await
}

odoo_orm::method! {
    /// `execute()` (res_config.py:347): called when settings are saved.
    ///
    /// This method will call `set_values` and will install/uninstall any
    /// modules defined by `module_` Boolean fields and then trigger a web
    /// client reload.
    ///
    /// .. warning::
    ///
    /// ```text
    /// This method **SHOULD NOT** be overridden, in most cases what you
    /// want to override is `~set_values()` since `~execute()` does little
    /// more than simply call `~set_values()`.
    ///
    /// The part that installs/uninstalls modules **MUST ALWAYS** be at the
    /// end of the transaction, otherwise there's a big risk of registry
    /// <-> database desynchronisation.
    /// ```
    async fn execute_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        if !recs.env().is_admin().await? {
            return Err(OdooError::access("Only administrators can change the settings"));
        }

        // Python: `self = self.with_context(active_test=False)`
        let recs = recs.with_context(vals! {"active_test": false});
        let classified = get_classified_fields(&recs, None).await?;
        // set_values() may install modules as a side effect (e.g. loading a
        // chart template), the unchecked boxes of such modules must not be
        // read as a request to uninstall them
        let installed_modules = classified
            .modules
            .filtered(|module| {
                Box::pin(async move {
                    Ok(module
                        .get("state")
                        .await?
                        .as_str()
                        .map(|state| state == "installed" || state == "to upgrade")
                        .unwrap_or(false))
                })
            })
            .await?;

        recs.call("set_values", &[], &Object::new()).await?;

        // module fields: install/uninstall the selected modules
        let settings = recs.clone();
        let to_install = classified
            .modules
            .filtered(move |module| {
                let settings = settings.clone();
                Box::pin(async move {
                    let module_name = module.get("name").await?.to_string();
                    let checked = settings.get(&format!("module_{module_name}")).await?;
                    let state = module.get("state").await?.to_string();
                    Ok(checked.is_truthy() && state != "installed")
                })
            })
            .await?;
        let settings = recs.clone();
        let to_uninstall = installed_modules
            .filtered(move |module| {
                let settings = settings.clone();
                Box::pin(async move {
                    let module_name = module.get("name").await?.to_string();
                    let checked = settings.get(&format!("module_{module_name}")).await?;
                    let state = module.get("state").await?.to_string();
                    Ok(!checked.is_truthy() && (state == "installed" || state == "to upgrade"))
                })
            })
            .await?;

        if !to_install.is_empty() || !to_uninstall.is_empty() {
            recs.env().flush_all().await?;
        }

        if !to_uninstall.is_empty() {
            let context = vals! {
                "default_module_ids": Value::from_vec(
                    to_uninstall.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
                ),
            };
            return Ok(Ret::Value(v!({
                "type": "ir.actions.act_window",
                "target": "new",
                "name": "Uninstall modules",
                "view_mode": "form",
                "res_model": "base.module.uninstall",
                "context": context,
            })));
        }

        install_modules(&recs, &to_install).await?;

        // Python: `config = self.env['res.config'].next() or {}`
        let config = match recs.model("res.config").call("next", &[], &Object::new()).await? {
            Ret::Value(config) if config.is_truthy() => config,
            _ => v!({}),
        };
        if config
            .get("type")
            .map(|type_| type_.as_str() != Some("ir.actions.act_window_close"))
            .unwrap_or(true)
        {
            return Ok(Ret::Value(config));
        }

        // force client-side reload (update user menu and current view)
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "reload",
        })))
    }
}

odoo_orm::method! {
    /// `cancel()` (res_config.py:408): ignore the current record, and send the
    /// action to reopen the view.
    async fn cancel_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let actions = recs
            .model("ir.actions.act_window")
            .search(&v!([v!(["res_model", "=", recs.model_name()])]), 0, Some(1), None)
            .await?;
        if !actions.is_empty() {
            let rows = actions.read(None, "_classic_read").await?;
            return match rows.into_iter().next() {
                Some(row) => Ok(Ret::Value(Value::Object(row))),
                // Python: `actions.read()[0]` raises IndexError
                None => Err(OdooError::internal("list index out of range")),
            };
        }
        Ok(Ret::Value(v!({})))
    }
}

odoo_orm::method! {
    /// `_compute_display_name()` (res_config.py:415): override display_name
    /// method to return an appropriate configuration wizard name, and not the
    /// generated name.
    #[allow(non_snake_case)]
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let action = recs
            .model("ir.actions.act_window")
            .search(&v!([v!(["res_model", "=", recs.model_name()])]), 0, Some(1), None)
            .await?;
        // Python: `self.display_name = action.name or self._name`
        let action_name = action.get("name").await?;
        let display_name = if action_name.is_truthy() {
            action_name
        } else {
            Value::from(recs.model_name())
        };
        for record in recs.iter() {
            record.set("display_name", display_name.clone()).await?;
        }
        Ok(Ret::None)
    }
}

/// `get_option_path(menu_xml_id)` (res_config.py:422): fetch the path to a
/// specified configuration view and the action id to access it.
///
/// :param menu_xml_id: the xml id of the menuitem where the view is located,
///     structured as follows: module_name.menuitem_xml_id (e.g.:
///     "sales_team.menu_sale_config")
/// :return: a 2-value tuple where
///
///   - t[0]: string: full path to the menuitem (e.g.: "Settings/Configuration/Sales")
///   - t[1]: int or long: id of the menuitem's action
async fn get_option_path_impl(recs: &Records, menu_xml_id: &str) -> OdooResult<(String, Value)> {
    let ir_ui_menu = recs
        .env()
        .ref_(menu_xml_id, true)
        .await?
        .ok_or_else(|| OdooError::internal(format!("No record found for unique ID {menu_xml_id}")))?;
    let complete_name = ir_ui_menu.get("complete_name").await?.to_string();
    // Python: `ir_ui_menu.action.id` -- a reference value `model,id`; an empty
    // action yields False
    let action = ir_ui_menu.get("action").await?;
    let action_id = match action.as_i64() {
        Some(id) => Value::Int(id),
        None => odoo_orm::fields_reference::reference_parse(&action)
            .map(|(_, id)| Value::Int(id))
            .unwrap_or_else(|| v!(false)),
    };
    Ok((complete_name, action_id))
}

odoo_orm::method! {
    /// `get_option_path(menu_xml_id)` (res_config.py:422).
    async fn get_option_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let menu_xml_id: String = p.get("menu_xml_id", String::new())?;
        p.done()?;
        let (path, action_id) = get_option_path_impl(recs, &menu_xml_id).await?;
        Ok(Ret::Value(Value::Tuple(vec![Value::from(path), action_id])))
    }
}

/// `get_option_name(full_field_name)` (res_config.py:437): fetch the human
/// readable name of a specified configuration option.
///
/// :param full_field_name: the full name of the field, structured as follows:
///     model_name.field_name (e.g.: "sale.config.settings.fetchmail_lead")
/// :return: human readable name of the field (e.g.: "Create leads from
///     incoming mails")
async fn get_option_name_impl(recs: &Records, full_field_name: &str) -> OdooResult<String> {
    // Python: `model_name, field_name = full_field_name.rsplit('.', 1)`
    let Some((model_name, field_name)) = full_field_name.rsplit_once('.') else {
        return Err(OdooError::internal(format!(
            "ValueError: not enough values to unpack (expected 2, got 1): {full_field_name:?}"
        )));
    };
    let descriptions = recs
        .model(model_name)
        .fields_get(Some(&[field_name.to_string()]), None)
        .await?;
    let description = descriptions
        .get(field_name)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?;
    Ok(description.get("string").map(Value::to_string).unwrap_or_else(|| "None".to_string()))
}

odoo_orm::method! {
    /// `get_option_name(full_field_name)` (res_config.py:437).
    async fn get_option_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let full_field_name: String = p.get("full_field_name", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(get_option_name_impl(recs, &full_field_name).await?)))
    }
}

/// The `%(menu:...)s` / `%(field:...)s` references of a config warning message
/// (Python: `re.findall(regex_path, msg, flags=re.I)` with
/// ``regex_path = r'%\(((?:menu|field):[a-z_\.]*)\)s'``).
fn config_warning_references(msg: &str) -> Vec<String> {
    static REGEX_PATH: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)%\(((?:menu|field):[a-z_\.]*)\)s").unwrap());
    REGEX_PATH
        .captures_iter(msg)
        .map(|captures| captures[1].to_string())
        .collect()
}

/// Python's `msg % values` for the named form (`%(key)s`), with `%%` escapes.
/// Python semantics with a mapping on the right: a bare conversion (`%s`)
/// renders the mapping itself, and a second bare one raises the formatting
/// error; any other conversion character is refused.
fn percent_substitute(msg: &str, values: &Object) -> OdooResult<String> {
    let mut out = String::new();
    let mut bare_used = false;
    let mut chars = msg.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        match chars.peek() {
            Some('%') => {
                chars.next();
                out.push('%');
            }
            Some('(') => {
                chars.next();
                let mut name = String::new();
                for c in chars.by_ref() {
                    if c == ')' {
                        break;
                    }
                    name.push(c);
                }
                let conv = chars
                    .next()
                    .ok_or_else(|| OdooError::internal("ValueError: incomplete format"))?;
                if conv != 's' {
                    return Err(OdooError::internal(format!(
                        "ValueError: unsupported format character {conv:?}"
                    )));
                }
                let value = values
                    .get(&name)
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {name:?}")))?;
                out.push_str(&value.to_string());
            }
            Some(&conv) => {
                chars.next();
                if conv != 's' {
                    return Err(OdooError::internal(format!(
                        "ValueError: unsupported format character {conv:?}"
                    )));
                }
                if bare_used {
                    return Err(OdooError::internal("TypeError: not enough arguments for format string"));
                }
                bare_used = true;
                // Python: the mapping itself is the positional argument
                out.push_str(&Value::Object(values.clone()).to_string());
            }
            None => return Err(OdooError::internal("ValueError: incomplete format")),
        }
    }
    Ok(out)
}

odoo_orm::method! {
    /// `get_config_warning(msg)` (res_config.py:450): helper returning a
    /// Warning exception with the given message where the ``%(field:xxx)s``
    /// and/or ``%(menu:yyy)s`` are replaced by the human readable field's name
    /// and/or menuitem's full path.
    ///
    /// The Python returns the exception object for the caller to raise; the
    /// port returns it as the call's error.
    async fn get_config_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let msg: String = p.get("msg", String::new())?;
        p.done()?;
        let recs = recs.sudo(true);

        // Process the message
        // 1/ find the menu and/or field references, put them in a list
        let references = config_warning_references(&msg);

        // 2/ fetch the menu and/or field replacement values (full path and
        //    human readable field's name) and the action_id if any
        let mut values: Object = Object::new();
        let mut action_id: Option<Value> = None;
        for item in &references {
            let Some((ref_type, reference)) = item.split_once(':') else {
                return Err(OdooError::internal(format!(
                    "ValueError: not enough values to unpack (expected 2, got 1): {item:?}"
                )));
            };
            if ref_type == "menu" {
                let (path, id) = get_option_path_impl(&recs, reference).await?;
                values.insert(item.clone(), Value::from(path));
                action_id = Some(id);
            } else if ref_type == "field" {
                let name = get_option_name_impl(&recs, reference).await?;
                values.insert(item.clone(), Value::from(name));
            }
        }

        // 3/ substitute and return the result
        let message = percent_substitute(&msg, &values)?;
        if let Some(action_id) = action_id {
            return Err(OdooError::RedirectWarning {
                message,
                action: action_id,
                button_text: "Go to the configuration panel".to_string(),
                additional_context: null,
            });
        }
        Err(OdooError::user(message))
    }
}

odoo_orm::method! {
    /// `create(vals_list)` (res_config.py:522).
    ///
    /// Optimisation: saving a res.config.settings even without changing any
    /// values will trigger the write of all related values. This in turn may
    /// trigger chain of further recomputation. To avoid it, delete values
    /// that were not changed.
    async fn create_settings(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list: Vec<Object> = match &vals_list_value {
            // backward compatibility: `vals_list` may be a dictionary
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            _ => Vec::<Value>::from_value(&vals_list_value)?
                .iter()
                .map(Object::from_value)
                .collect::<OdooResult<Vec<_>>>()?,
        };

        let model = recs.browse(());
        for vals in &mut vals_list {
            for field in recs.class().fields.values() {
                if !(vals.contains_key(&field.name)
                    && field.related.is_some()
                    && !matches!(field.readonly, Some(true)))
                {
                    continue;
                }
                // we write on a related field like
                // qr_code = fields.Boolean(related='company_id.qr_code', readonly=False)
                let mut parts = field.related.as_deref().unwrap_or_default().split('.');
                let fname0 = parts.next().unwrap_or_default().to_string();
                let fnames: Vec<&str> = parts.collect();
                if !vals.contains_key(&fname0) {
                    continue;
                }

                // determine the current value
                let field0 = recs.class().get_field(&fname0)?;
                let raw = vals.get(&fname0).cloned().unwrap_or(Value::Null);
                let mut old_value = field0.convert_to_cache(&raw, &model, true).await?;
                old_value = field0.convert_to_record(&old_value, &model).await?;
                let mut current_field = field0.clone();
                for fname in &fnames {
                    old_value = navigate_record_value(recs, &old_value, fname, &mut current_field).await?;
                }

                // determine the new value
                let raw = vals.get(&field.name).cloned().unwrap_or(Value::Null);
                let mut new_value = field.convert_to_cache(&raw, &model, true).await?;
                new_value = field.convert_to_record(&new_value, &model).await?;

                // drop if the value is the same
                if old_value.py_eq(&new_value) {
                    vals.shift_remove(&field.name);
                }
            }
        }

        let cleaned_args =
            vec![Value::from_vec(vals_list.into_iter().map(Value::Object).collect::<Vec<_>>())];
        cx.call_super(recs, &cleaned_args, kwargs).await
    }
}

/// `old_value[:1][fname]` (res_config.py:543): the value of field ``fname`` on
/// the first record of the record-shaped ``value``. The port navigates through
/// the ids: a relational cache value travels as id(s) (contract §6), and
/// ``current_field`` walks the related path along.
async fn navigate_record_value(
    recs: &Records,
    value: &Value,
    fname: &str,
    current_field: &mut FieldDef,
) -> OdooResult<Value> {
    let comodel = current_field.comodel().unwrap_or_default().to_string();
    if comodel.is_empty() {
        return Err(OdooError::internal(format!(
            "Field {} is not relational, cannot walk the related path",
            current_field.display_name(),
        )));
    }
    let ids: Vec<Id> = match value {
        Value::Int(id) if *id != 0 => vec![Id::Db(*id)],
        Value::Array(items) | Value::Tuple(items) => items
            .iter()
            .filter_map(Value::as_i64)
            .filter(|id| *id != 0)
            .map(Id::Db)
            .collect(),
        Value::Bool(false) | Value::Null => Vec::new(),
        _ => {
            return Err(OdooError::internal(format!(
                "cannot navigate through {} along a related path",
                value.py_repr()
            )))
        }
    };
    // Python: `old_value[:1]` -- the first record only
    let records = recs.model(&comodel).browse(ids.into_iter().take(1).collect::<Vec<_>>());
    let related_field = records.class().get_field(fname)?.clone();
    *current_field = related_field;
    if records.is_empty() {
        // Python: an empty recordset's relational field value
        return Ok(v!(false));
    }
    records.get(fname).await
}

odoo_orm::method! {
    /// `action_open_template_user()` (res_config.py:555).
    async fn action_open_template_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env["ir.actions.actions"]._for_xml_id("base.action_res_users")`
        let mut action = match recs
            .model("ir.actions.actions")
            .call("_for_xml_id", &[v!("base.action_res_users")], &Object::new())
            .await?
        {
            Ret::Value(Value::Object(action)) => action,
            _ => {
                return Err(OdooError::internal(
                    "ir.actions.actions._for_xml_id() did not return a dict",
                ))
            }
        };
        let template_user_id = match recs
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_int", &[v!("base.template_portal_user_id")], &Object::new())
            .await?
        {
            Ret::Value(value) => value.to_i64().unwrap_or(0),
            _ => return Err(OdooError::internal("ir.config_parameter.get_int() did not return a value")),
        };
        let ids = if template_user_id != 0 { vec![Id::Db(template_user_id)] } else { Vec::new() };
        let template_user = recs.model("res.users").browse(ids);
        if template_user.exists().await?.is_empty() {
            return Err(OdooError::user("Invalid template user. It seems it has been deleted."));
        }
        action.insert("res_id".into(), Value::Int(template_user_id));
        let view_users_form = recs
            .env()
            .ref_("base.view_users_form", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID base.view_users_form"))?;
        let views = Value::from_vec(vec![Value::from_vec(vec![
            Value::Int(view_users_form.id()?.as_i64().unwrap_or(0)),
            v!("form"),
        ])]);
        action.insert("views".into(), views);
        Ok(Ret::Value(Value::Object(action)))
    }
}

/// The model classes of this unit, in the order of the Python files
/// (`res_config.py`, then the four wizard files).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    let mut defs: Vec<Arc<dyn ModelDef>> = vec![Arc::new(ResConfig), Arc::new(ResConfigSettings)];
    defs.extend(base_language_install::defs());
    defs.extend(base_import_language::defs());
    defs.extend(base_export_language::defs());
    defs.extend(wizard_ir_model_menu_create::defs());
    defs
}

// ---------------------------------------------------------------------------
// Tests -- the pure classification and message-formatting logic of
// `res_config.py`, with the expectations of `base/tests/test_res_config.py`
// (its database-free parts: the `%(field:...)s` / `%(menu:...)s` messages).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// A field with the given type, as the classification receives it.
    fn field_of_type(ty: FieldType, name: &str) -> FieldDef {
        match ty {
            FieldType::Boolean => FieldDef::boolean(name),
            FieldType::Selection => FieldDef::selection(name, odoo_orm::fields::SelectionSpec::Static(vec![])),
            FieldType::Char => FieldDef::char(name),
            FieldType::Text => FieldDef::text(name),
            FieldType::Integer => FieldDef::integer(name),
            FieldType::Float => FieldDef::float(name),
            FieldType::Many2one => FieldDef::many2one(name, "res.partner"),
            FieldType::Datetime => FieldDef::datetime(name),
            _ => FieldDef::char(name),
        }
    }

    fn attrs(
        default_model: Option<&str>,
        config_parameter: Option<&str>,
        group: Option<&str>,
        implied_group: Option<&str>,
    ) -> ConfigFieldAttrs {
        ConfigFieldAttrs {
            default_model: default_model.map(str::to_string),
            config_parameter: config_parameter.map(str::to_string),
            group: group.map(str::to_string),
            implied_group: implied_group.map(str::to_string),
        }
    }

    #[test]
    fn test_classify_default_fields() {
        // `default_foo = fields.Char(..., default_model='my.model')`
        let field = field_of_type(FieldType::Char, "default_foo");
        let classified = classify_field("default_foo", &field, &attrs(Some("my.model"), None, None, None)).unwrap();
        assert_eq!(
            classified,
            ClassifiedField::Default {
                name: "default_foo".to_string(),
                default_model: "my.model".to_string(),
                field: "foo".to_string(),
            }
        );
        // without the attribute, the Python raises
        let err = classify_field("default_foo", &field, &attrs(None, None, None, None)).unwrap_err();
        assert!(err.to_string().contains("without attribute 'default_model'"), "{err}");
    }

    #[test]
    fn test_classify_group_fields() {
        // `group_bar = fields.Boolean(..., group='base.group_user', implied_group='my.group')`
        let field = field_of_type(FieldType::Boolean, "group_bar");
        let classified = classify_field(
            "group_bar",
            &field,
            &attrs(None, None, Some("base.group_user"), Some("my.group")),
        )
        .unwrap();
        assert_eq!(
            classified,
            ClassifiedField::Group {
                name: "group_bar".to_string(),
                group_xmlids: vec!["base.group_user".to_string()],
                implied_group: "my.group".to_string(),
            }
        );
        // several groups, comma-separated
        let classified = classify_field(
            "group_bar",
            &field,
            &attrs(
                None,
                None,
                Some("base.group_user,base.group_multi_company"),
                Some("my.group"),
            ),
        )
        .unwrap();
        assert_eq!(
            classified,
            ClassifiedField::Group {
                name: "group_bar".to_string(),
                group_xmlids: vec!["base.group_user".to_string(), "base.group_multi_company".to_string()],
                implied_group: "my.group".to_string(),
            }
        );
        // a selection field is accepted too ('0' / '1' values)
        let selection = field_of_type(FieldType::Selection, "group_sel");
        let classified = classify_field(
            "group_sel",
            &selection,
            &attrs(None, None, None, Some("my.group")),
        )
        .unwrap();
        // Python: `getattr(field, 'group', 'base.group_user')` -- the default
        assert_eq!(
            classified,
            ClassifiedField::Group {
                name: "group_sel".to_string(),
                group_xmlids: vec!["base.group_user".to_string()],
                implied_group: "my.group".to_string(),
            }
        );
        // a wrong type raises
        let char_field = field_of_type(FieldType::Char, "group_x");
        let err = classify_field("group_x", &char_field, &attrs(None, None, None, Some("my.group")))
            .unwrap_err();
        assert!(err.to_string().contains("must have type 'boolean' or 'selection'"), "{err}");
        // a missing implied_group raises
        let err = classify_field("group_bar", &field, &attrs(None, None, None, None)).unwrap_err();
        assert!(err.to_string().contains("without attribute 'implied_group'"), "{err}");
    }

    #[test]
    fn test_classify_module_fields() {
        // `module_baz = fields.Boolean(...)` -- no attribute needed
        let field = field_of_type(FieldType::Boolean, "module_baz");
        let classified = classify_field("module_baz", &field, &attrs(None, None, None, None)).unwrap();
        assert_eq!(
            classified,
            ClassifiedField::Module { name: "module_baz".to_string(), module_name: "baz".to_string() }
        );
        // a wrong type raises
        let char_field = field_of_type(FieldType::Char, "module_x");
        let err = classify_field("module_x", &char_field, &attrs(None, None, None, None)).unwrap_err();
        assert!(err.to_string().contains("must have type 'boolean' or 'selection'"), "{err}");
    }

    #[test]
    fn test_classify_config_fields() {
        // `config_qux = fields.Char(..., config_parameter='my.parameter')`
        let field = field_of_type(FieldType::Char, "config_qux");
        let classified =
            classify_field("config_qux", &field, &attrs(None, Some("my.parameter"), None, None)).unwrap();
        assert_eq!(
            classified,
            ClassifiedField::Config {
                name: "config_qux".to_string(),
                config_parameter: "my.parameter".to_string(),
            }
        );
        // every accepted type classifies
        for ty in [
            FieldType::Boolean,
            FieldType::Integer,
            FieldType::Float,
            FieldType::Char,
            FieldType::Selection,
            FieldType::Many2one,
            FieldType::Datetime,
        ] {
            let field = field_of_type(ty, "config_qux");
            classify_field("config_qux", &field, &attrs(None, Some("my.parameter"), None, None))
                .unwrap_or_else(|err| panic!("{ty:?}: {err}"));
        }
        // an empty config_parameter is not a config field (Python: the
        // attribute must be truthy)
        let classified = classify_field("config_qux", &field, &attrs(None, Some(""), None, None)).unwrap();
        assert_eq!(classified, ClassifiedField::Other("config_qux".to_string()));
        // a wrong type raises
        let text_field = field_of_type(FieldType::Text, "config_t");
        let err =
            classify_field("config_t", &text_field, &attrs(None, Some("my.parameter"), None, None))
                .unwrap_err();
        assert!(
            err.to_string()
                .contains("must have type 'boolean', 'integer', 'float', 'char', 'selection', 'many2one' or 'datetime'"),
            "{err}"
        );
    }

    #[test]
    fn test_classify_other_fields() {
        let field = field_of_type(FieldType::Char, "other_field");
        let classified = classify_field("other_field", &field, &attrs(None, None, None, None)).unwrap();
        assert_eq!(classified, ClassifiedField::Other("other_field".to_string()));
    }

    // The messages of `get_config_warning`, as `base/tests/test_res_config.py`
    // builds them (test_20/test_30):

    /// test_20: both a field and a menu reference are found, in order.
    #[test]
    fn test_config_warning_references() {
        let error_msg = "WarningRedirect test string: %(field:res.partner.lang)s - \
                         %(menu:base.menu_action_res_users)s.";
        assert_eq!(
            config_warning_references(error_msg),
            vec![
                "field:res.partner.lang".to_string(),
                "menu:base.menu_action_res_users".to_string(),
            ]
        );
        // test_30: a field reference only
        let error_msg_wo_menu = "WarningRedirect test string: %(field:res.partner.lang)s.";
        assert_eq!(
            config_warning_references(error_msg_wo_menu),
            vec!["field:res.partner.lang".to_string()]
        );
    }

    /// The `msg % values` substitution of `get_config_warning`: the final
    /// message has the references replaced by the human readable names.
    #[test]
    fn test_percent_substitute() {
        // the expected shape of test_20's expected_final_error_msg
        let error_msg = "WarningRedirect test string: %(field:res.partner.lang)s - \
                         %(menu:base.menu_action_res_users)s.";
        let values = vals! {
            "field:res.partner.lang": "Language",
            "menu:base.menu_action_res_users": "Settings/Users/Users",
        };
        assert_eq!(
            percent_substitute(error_msg, &values).unwrap(),
            "WarningRedirect test string: Language - Settings/Users/Users."
        );
        // the `%%` escape of the docstring example stays literal; Python
        // renders a bare `%s` as the mapping itself
        let escaped = "Cannot find any account journal of %s type. See %%(menu:account.menu_account_config)s.";
        let values = vals! {"menu:account.menu_account_config": "Configuration/Journals"};
        assert_eq!(
            percent_substitute(escaped, &values).unwrap(),
            "Cannot find any account journal of {'menu:account.menu_account_config': 'Configuration/Journals'} \
             type. See %(menu:account.menu_account_config)s."
        );
        // a missing key is the Python KeyError
        let values = vals! {};
        let err = percent_substitute(error_msg, &values).unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
    }

    // A `_get` stand-in for the `ir.module.module` of the fixture.
    odoo_orm::method! {
        async fn module_get_stub(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Records(recs.model("ir.module.module").browse(())))
        }
    }

    /// A registry with a settings model and the `ir.module.module` stand-in,
    /// built like `models_recordset.rs`' tests do (no database involved).
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_res_config", Vec::new());
        let mut settings = ModelClass::new(
            "res.config.settings",
            ModelMeta::new("res.config.settings").transient(),
        );
        settings.fields.insert("id".into(), FieldDef::id());
        settings.fields.insert("module_baz".into(), FieldDef::boolean("module_baz").string("Baz"));
        settings.fields.insert("default_foo".into(), FieldDef::char("default_foo").string("Foo"));
        settings.fields.insert("other_field".into(), FieldDef::char("other_field").string("Other"));
        // the methods of this unit, as the registry composition would install them
        for method in ResConfigSettings.methods() {
            settings.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("res.config.settings", Arc::new(settings));
        let mut module = ModelClass::new("ir.module.module", ModelMeta::new("ir.module.module"));
        module.fields.insert("id".into(), FieldDef::id());
        module.fields.insert("name".into(), FieldDef::char("name"));
        module.fields.insert("state".into(), FieldDef::char("state"));
        module.methods.insert(
            "_get".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get", module_get_stub)])),
        );
        registry.set_model("ir.module.module", Arc::new(module));
        Arc::new(registry)
    }

    fn settings_recs(env: &Environment) -> Records {
        let class = env.registry().get_model("res.config.settings").unwrap();
        Records::new(env.clone(), class, ())
    }

    /// A minimal `block_on` for the async tests (the unit crate has no tokio
    /// dev-dependency): parks the thread until the future completes.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        use std::sync::Arc;
        use std::task::{Context, Poll, Wake, Waker};

        struct ThreadWaker(std::thread::Thread);
        impl Wake for ThreadWaker {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }

        let mut fut = Box::pin(fut);
        let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
        let mut cx = Context::from_waker(&waker);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::park(),
            }
        }
    }

    /// `_get_classified_fields` on the fixture: `module_` fields resolve to
    /// the module recordset, the other unprefixed fields land in `other`.
    #[test]
    fn test_get_classified_fields() {
        block_on(async {
            let registry = test_registry();
            let env = Environment::detached(registry);
            let recs = settings_recs(&env);

            let classified =
                get_classified_fields(&recs, Some(&["module_baz".to_string(), "other_field".to_string()]))
                    .await
                    .unwrap();
            assert!(classified.defaults.is_empty());
            assert!(classified.groups.is_empty());
            assert!(classified.configs.is_empty());
            // `module_baz` was classified as a module (and resolved through
            // `ir.module.module._get`, which returns an empty recordset here)
            assert!(classified.modules.is_empty());
            assert_eq!(classified.others, vec!["other_field".to_string()]);

            // the registered form serializes the same result with ids
            let ret = recs
                .call(
                    "_get_classified_fields",
                    &[Value::from_vec(vec![v!("module_baz")])],
                    &Object::new(),
                )
                .await
                .unwrap();
            let Ret::Value(value) = ret else { panic!("expected a value") };
            let module_ids = value.get("module").and_then(Value::as_slice).unwrap();
            assert!(module_ids.is_empty());
            assert!(value.get("other").and_then(Value::as_slice).unwrap().is_empty());
        });
    }

    /// A `default_` field without `default_model` raises, as in Python.
    #[test]
    fn test_get_classified_fields_missing_default_model() {
        block_on(async {
            let registry = test_registry();
            let env = Environment::detached(registry);
            let recs = settings_recs(&env);
            let err = get_classified_fields(&recs, Some(&["default_foo".to_string()]))
                .await
                .unwrap_err();
            assert!(err.to_string().contains("without attribute 'default_model'"), "{err}");
        });
    }
}
