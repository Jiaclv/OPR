//! Port of `odoo/orm/models.py` lines 2677-2795 — the field definitions
//! service and the field access checks of `BaseModel`: `fields_get`,
//! `has_field_access`, `_has_field_access`, `check_field_access` and the
//! deprecated `_check_field_access` (unit: orm-read).
//!
//! `fields_get` builds the description of every field with `Field.
//! get_description(env, attributes)` (fields.py:996). That function lives in
//! `fields.py`, whose port (`crate::fields`) belongs to another unit, so it is
//! ported here as [`get_description`]: it reads the same data the Python
//! `_description_*` properties read. The groupability and aggregator probes
//! run the landed `_read_group_groupby` / `_read_group_select`; the
//! sortability probe is still a `todo!()` (it bottoms out in the
//! `Query._order_groupby` bookkeeping of `query.rs`, unit orm-domain), like
//! the translated labels (ir.model.fields, the base addon).

use odoo::prelude::*;

use std::sync::Arc;

use crate::fields::{field_key, FieldArgs, FieldDef, GroupsSpec, MethodSpec};
use crate::method::{Method, Params, Ret};
use crate::records::Records;

/// `models.py:115`: the marker `groups` value preventing any access to a
/// field through the ORM (except for sudo mode).
pub const NO_ACCESS: &str = ".";

impl Records {
    /// `fields_get(allfields=None, attributes=None)` (models.py:2677): return
    /// the definition of each field, as a dictionary (indexed by field name)
    /// of dictionaries. The `_inherits`'d fields are included. The string,
    /// help and selection (if present) attributes are translated.
    pub async fn fields_get(&self, allfields: Option<&[String]>, attributes: Option<&[String]>) -> OdooResult<Object> {
        let mut res = Object::new();
        for (fname, field) in &self.class().fields {
            if allfields.is_some_and(|names| !names.iter().any(|name| name == fname)) {
                continue;
            }
            if !self.has_field_access(field, "read").await? {
                continue;
            }
            let mut description = get_description(field, self, attributes).await?;
            if let Some(readonly) = description.get_mut("readonly") {
                // Python: `description['readonly'] = description['readonly'] or
                // not self.has_field_access(field, 'write')`
                let readonly_or_not_writable = readonly.is_truthy() || !self.has_field_access(field, "write").await?;
                *readonly = Value::from(readonly_or_not_writable);
            }
            res.insert(fname.clone(), Value::Object(description));
        }
        Ok(res)
    }

    /// `has_field_access(field, operation)` (models.py:2703): determine
    /// whether the user access rights allow the given operation on the given
    /// field. The `read` results are memoized on the environment.
    pub async fn has_field_access(&self, field: &FieldDef, operation: &str) -> OdooResult<bool> {
        if operation == "read" {
            let env = self.env();
            let key = field_key(&field.model_name, &field.name);
            if env.su() || env.is_field_access_memoized(&key) {
                return Ok(true);
            }
            if self._has_field_access(field, "read").await? {
                env.memoize_field_access(key);
                return Ok(true);
            }
            return Ok(false);
        }
        self._has_field_access(field, operation).await
    }

    /// `_has_field_access(field, operation)` (models.py:2722): the actual
    /// implementation of [`Records::has_field_access`]; override it to
    /// customize the access to fields.
    pub async fn _has_field_access(&self, field: &FieldDef, operation: &str) -> OdooResult<bool> {
        let _ = operation;
        // `if not field.groups or self.env.su: return True`
        let Some(groups) = &field.groups else { return Ok(true) };
        if self.env().su() {
            return Ok(true);
        }
        // Python: `if field.groups == NO_ACCESS: return False`, then
        // `return self.env.user.has_groups(field.groups)`. The port resolves
        // the groups to their csv form first (the port's `groups` parameter
        // may be a method; the Python attribute is always the csv string).
        let xmlids = match groups {
            GroupsSpec::XmlIds(xmlids) => xmlids.clone(),
            GroupsSpec::Method(MethodSpec::Static(value)) => value.to_string(),
            GroupsSpec::Method(MethodSpec::Name(name)) => match self.call(name, &[], &Object::new()).await? {
                Ret::Value(value) => value.to_string(),
                _ => {
                    return Err(OdooError::internal(format!(
                        "groups method {name:?} of field {} did not return a value",
                        field.display_name(),
                    )))
                }
            },
            GroupsSpec::Method(MethodSpec::Closure(func)) => {
                // the closure form has the full method calling convention
                // (the same shape as the Name form resolves through the chain)
                let chain = Arc::new(crate::model_class::MethodChain::from_methods(Vec::new()));
                let mut cx = crate::method::MethodCtx::new(chain, 0);
                match func(self, &[], &Object::new(), &mut cx).await? {
                    Ret::Value(value) => value.to_string(),
                    _ => {
                        return Err(OdooError::internal(format!(
                            "groups method of field {} did not return a value",
                            field.display_name(),
                        )))
                    }
                }
            }
            GroupsSpec::Method(MethodSpec::Default(func)) => func(self).await?.to_string(),
        };
        if xmlids == NO_ACCESS {
            return Ok(false);
        }
        let ret = self
            .env()
            .user()
            .call("has_groups", &[Value::from(xmlids.as_str())], &Object::new())
            .await?;
        Ok(match ret {
            Ret::Value(value) => value.is_truthy(),
            Ret::Records(records) => !records.is_empty(),
            Ret::None => false,
        })
    }

    /// `check_field_access(field, operation)` (models.py:2737): check the
    /// user access rights on the given field; an `AccessError` when the user
    /// is not allowed to access it. The `read` results are memoized on the
    /// environment.
    pub async fn check_field_access(&self, field: &FieldDef, operation: &str) -> OdooResult<()> {
        let env = self.env();
        if operation == "read" {
            let key = field_key(&field.model_name, &field.name);
            if env.su() || env.is_field_access_memoized(&key) {
                return Ok(());
            }
            if self._has_field_access(field, "read").await? {
                env.memoize_field_access(key);
                return Ok(());
            }
        } else if self._has_field_access(field, operation).await? {
            return Ok(());
        }

        log::info!(
            "Access Denied by ACLs for operation: {}, uid: {}, model: {}, field: {}",
            operation,
            env.uid(),
            self.model_name(),
            field.name,
        );

        // Python: `description = self.env['ir.model']._get(self._name).name`
        // (Box::pin cuts the check_field_access → get → field_get recursion)
        let description = match env.model("ir.model").call("_get", &[Value::from(self.model_name())], &Object::new()).await? {
            Ret::Records(model) => Box::pin(model.get("name")).await?.to_string(),
            _ => return Err(OdooError::internal("ir.model._get() did not return a recordset")),
        };

        let mut error_msg = format!(
            "You do not have enough rights to access the field \"{field}\" \
             on {document_kind} ({document_model}). \
             Please contact your system administrator.\n\nOperation: {operation}",
            field = field.name,
            document_kind = description,
            document_model = self.model_name(),
        );

        // The extra debug information is only shown to the group_no_one users
        let is_no_one = match self
            .env()
            .user()
            .call("_has_group", &[Value::from("base.group_no_one")], &Object::new())
            .await?
        {
            Ret::Value(value) => value.is_truthy(),
            _ => false,
        };
        if is_no_one {
            let allowed_groups_msg = if groups_is_no_access(field) {
                "always forbidden".to_string()
            } else if field.groups.is_none() {
                "custom field access rules".to_string()
            } else {
                let mut groups_list = Vec::new();
                for xmlid in groups_xmlids(field) {
                    // Python: `self.env.ref(g)` — raises when the group does
                    // not exist
                    match env.ref_(&xmlid, true).await? {
                        Some(record) => groups_list.push(record),
                        None => return Err(OdooError::internal(format!("No record found for unique ID {xmlid}."))),
                    }
                }
                let res_groups = env.model("res.groups");
                let groups = res_groups.union(groups_list)?;
                // Box::pin cuts the check_field_access → sorted → get →
                // field_get recursion (the recordset unit's `field_get` calls
                // back into `check_field_access`)
                let groups = Box::pin(groups.sorted(Some("id"), false)).await?;
                let mut display_names = Vec::with_capacity(groups.len());
                for group in groups.iter() {
                    display_names.push(Box::pin(group.get("display_name")).await?.py_repr());
                }
                format!("allowed for groups {}", display_names.join(", "))
            };
            error_msg += &format!("\nUser: {}\nGroups: {}", env.uid(), allowed_groups_msg);
        }

        Err(OdooError::access(error_msg))
    }

    /// `_check_field_access(field, operation)` (models.py:2794): deprecated
    /// since 20.0, use [`Records::check_field_access`].
    pub async fn _check_field_access(&self, field: &FieldDef, operation: &str) -> OdooResult<()> {
        self.check_field_access(field, operation).await
    }
}

/// `field.groups == NO_ACCESS`.
fn groups_is_no_access(field: &FieldDef) -> bool {
    matches!(&field.groups, Some(GroupsSpec::XmlIds(xmlids)) if xmlids == NO_ACCESS)
}

/// `field.groups` as the csv list of group xml ids (the Python attribute is
/// always the csv string).
fn groups_xmlids(field: &FieldDef) -> Vec<String> {
    match &field.groups {
        Some(GroupsSpec::XmlIds(xmlids)) => {
            xmlids.split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_string).collect()
        }
        _ => Vec::new(),
    }
}

/// Whether the model does not override the given read-group method (Python:
/// `env.registry[model]._read_group_groupby is BaseModel._read_group_groupby`):
/// the most-derived implementation is the base one registered by
/// `base_model_methods()`.
fn uses_base_method(model: &Records, name: &str, base: crate::method::MethodFn) -> bool {
    match model.class().method_chain(name).and_then(|chain| chain.get(0)) {
        // Python: the attribute lookup fails on a model without the method
        None => true,
        Some(method) => std::ptr::fn_addr_eq(method.func, base),
    }
}

/// Whether a probe error means "not sortable/groupable/aggregable": Python
/// catches `(ValueError, AccessError)`; the port raises `AccessError` for the
/// field access and `Internal` where Python raises `ValueError` (invalid
/// specs), so both are caught.
fn is_probe_error(err: &OdooError) -> bool {
    matches!(err, OdooError::AccessError(_) | OdooError::Internal(_))
}

/// `BaseField._description_groupable(env)` (fields.py:1050): whether the field
/// can be used as a groupby — the shortcut, the inherited field, then the
/// `_read_group_groupby` probe on `Query(model).table`.
async fn description_groupable(field: &FieldDef, model: &Records) -> OdooResult<Value> {
    let env = model.env();
    // the shortcut: `self.column_type and (self.store or self.compute_sql)` —
    // the port has no compute_sql (dropped with the SQL-computed fields)
    if field.column_type().is_some() && field.store.unwrap_or(true) {
        return Ok(Value::Bool(true));
    }
    if field.inherited {
        // Python: `if self.inherited_field and self.inherited_field._description_groupable(env)`
        if let Ok(base_field) = crate::models_defaults::related_base_field(field, env.registry()) {
            let base_model = env.model(&base_field.model_name);
            // Box::pin cuts the async recursion through the related chain
            if Box::pin(description_groupable(&base_field, &base_model)).await?.is_truthy() {
                return Ok(Value::Bool(true));
            }
        }
    }
    if field.ty != crate::fields::FieldType::Many2many
        && uses_base_method(model, "_read_group_groupby", crate::models_read_group::_read_group_groupby)
    {
        // the default implementation has an edge case for many2many only
        return Ok(Value::Bool(false));
    }
    // Python: `if self.relational and getattr(env[self.comodel_name],
    // '_access_domain_heavy', False): return False` — the class attribute is
    // not carried by ModelMeta yet (model_class.rs); the `getattr` default
    // (False) applies, so comodels declaring `_access_domain_heavy` are not
    // excluded (see the status file).
    let groupby = if matches!(field.ty, crate::fields::FieldType::Date | crate::fields::FieldType::Datetime) {
        format!("{}:month", field.name)
    } else {
        field.name.clone()
    };
    let query = crate::query::Query::new(Some(model), None, None)?;
    match model._read_group_groupby(&query.table(), &groupby).await {
        Ok(_) => Ok(Value::Bool(true)),
        Err(err) if is_probe_error(&err) => Ok(Value::Bool(false)),
        Err(err) => Err(err),
    }
}

/// `BaseField._description_aggregator(env)` (fields.py:1071): the aggregator
/// of the field — the shortcut, the inherited field, `False` when the model
/// uses the base `_read_group_select`, then the `_read_group_select` probe on
/// `model._as_query(ordered=False).table`.
async fn description_aggregator(field: &FieldDef, model: &Records) -> OdooResult<Option<Value>> {
    let env = model.env();
    // the shortcut: `not self.aggregator or (self.column_type and (self.store or self.compute_sql))`
    if field.aggregator.is_none() || (field.column_type().is_some() && field.store.unwrap_or(true)) {
        return Ok(field.aggregator.clone().map(Value::from));
    }
    if field.inherited {
        // Python: `if self.inherited_field and self.inherited_field._description_aggregator(env)`
        if let Ok(base_field) = crate::models_defaults::related_base_field(field, env.registry()) {
            let base_model = env.model(&base_field.model_name);
            // Box::pin cuts the async recursion through the related chain
            if Box::pin(description_aggregator(&base_field, &base_model))
                .await?
                .is_some_and(|value| value.is_truthy())
            {
                return Ok(base_field.aggregator.clone().map(Value::from));
            }
        }
    }
    // Python: `env.registry[model]._read_group_select is
    // BaseModel._read_group_select` — the default implementation does not
    // handle additional fields
    if uses_base_method(model, "_read_group_select", crate::models_read_group::_read_group_select) {
        return Ok(Some(Value::Bool(false)));
    }
    // the `_access_domain_heavy` comodel exclusion applies here too (see
    // `description_groupable`)
    let query = model._as_query(false)?;
    let spec = format!("{}:{}", field.name, field.aggregator.clone().unwrap_or_default());
    match model._read_group_select(&query.table(), &spec).await {
        Ok(_) => Ok(field.aggregator.clone().map(Value::from)),
        Err(err) if is_probe_error(&err) => Ok(None),
        Err(err) => Err(err),
    }
}

/// `Field.get_description(env, attributes=None)` (fields.py:996): return a
/// dictionary that describes the field ``field``. The attributes are kept in
/// the alphabetical order of the Python `description_attrs` (built from
/// `dir()`), skipping the `None` values like Python does.
///
/// The remaining `todo!()` paths: the sortability of non-stored fields
/// (fields.py:1033, needs the `Query._order_groupby` accessors of `query.rs`,
/// unit orm-domain) and the translated labels (`ir.model.fields`, the base
/// addon).
async fn get_description(field: &FieldDef, model: &Records, attributes: Option<&[String]>) -> OdooResult<Object> {
    let env = model.env();
    let registry = env.registry();
    let mut desc = Object::new();
    // Python: `if attributes is not None and attr not in attributes: continue`
    let wanted = |attr: &str| attributes.is_none_or(|attrs| attrs.iter().any(|a| a == attr));
    macro_rules! desc_put {
        ($name:literal, $value:expr) => {
            if wanted($name) {
                // Python: `if value is not None: desc[attr] = value`
                if let Some(value) = ($value as Option<Value>) {
                    desc.insert($name.to_string(), value);
                }
            }
        };
    }
    // the shortcut of `_description_sortable` / `_description_groupable` /
    // `_description_aggregator`: `self.column_type and (self.store or
    // self.compute_sql)` — the port has no compute_sql
    let shortcut = field.column_type().is_some() && field.store.unwrap_or(true);

    // -- aggregator ---------------------------------------------------------
    let aggregator = if field.ty == crate::fields::FieldType::Monetary {
        // Monetary._description_aggregator (fields_numeric.py:213) has no
        // shortcut: it also checks that the currency field is aggregable
        if wanted("aggregator") {
            crate::fields_numeric::monetary_description_aggregator(field, model).await?.map(Value::from)
        } else {
            None
        }
    } else if wanted("aggregator") {
        // the base `_description_aggregator` (fields.py:1071)
        description_aggregator(field, model).await?
    } else {
        None
    };
    desc_put!("aggregator", aggregator);

    // -- allow_hierachy_operators (relational fields) ------------------------
    if field.ty.is_relational() && wanted("allow_hierachy_operators") {
        desc_put!(
            "allow_hierachy_operators",
            Some(Value::from(crate::fields_relational::description_allow_hierachy_operators(field, env).await?))
        );
    }

    // -- attachment (binary fields) ------------------------------------------
    if matches!(field.ty, crate::fields::FieldType::Binary | crate::fields::FieldType::Image) {
        desc_put!(
            "attachment",
            Some(Value::from(crate::fields_binary::description_attachment(field).unwrap_or(true)))
        );
    }

    // -- change_default / company_dependent / default_export_compatible -----
    // change_default and default_export_compatible are dropped parameters;
    // the Python class defaults apply
    desc_put!("change_default", Some(Value::Bool(false)));
    desc_put!("company_dependent", Some(Value::from(field.company_dependent)));
    desc_put!("default_export_compatible", Some(Value::Bool(false)));

    // -- definition_record / definition_record_field (properties) -------------
    if matches!(field.ty, crate::fields::FieldType::Properties | crate::fields::FieldType::PropertiesDefinition) {
        desc_put!(
            "definition_record",
            crate::fields_properties::definition_record(field).map(Value::from)
        );
        desc_put!(
            "definition_record_field",
            crate::fields_properties::definition_record_field(field).map(Value::from)
        );
    }

    // -- depends ---------------------------------------------------------------
    if wanted("depends") {
        let key = field_key(&field.model_name, &field.name);
        let depends = registry.field_depends.get(&key).cloned().unwrap_or_default();
        desc_put!("depends", Some(Value::from_vec(depends)));
    }

    // -- digits / min_display_digits (float fields) ------------------------------
    if field.ty == crate::fields::FieldType::Float {
        if wanted("digits") {
            desc_put!(
                "digits",
                crate::fields_numeric::float_description_digits(field, env)
                    .await?
                    .map(|(total, decimal)| Value::Tuple(vec![Value::from(total), Value::from(decimal)]))
            );
        }
        if wanted("min_display_digits") {
            desc_put!(
                "min_display_digits",
                crate::fields_numeric::float_description_min_display_digits(field, env).await?.map(Value::from)
            );
        }
    }

    // -- context / domain / relation / relation_field (relational fields) --------
    if field.ty.is_relational() {
        desc_put!(
            "context",
            crate::fields_relational::description_context(field).map(|context| Value::Object(context.clone()))
        );
        if wanted("domain") {
            desc_put!("domain", Some(crate::fields_relational::description_domain(field, env).await?));
        }
        desc_put!("relation", crate::fields_relational::description_relation(field).map(Value::from));
        if field.ty == crate::fields::FieldType::One2many {
            desc_put!(
                "relation_field",
                crate::fields_relational::description_relation_field(field).map(Value::from)
            );
        }
    }

    // -- exportable -----------------------------------------------------------------
    desc_put!("exportable", Some(Value::from(field.exportable.unwrap_or(true))));

    // -- falsy_value_label ------------------------------------------------------------
    // dropped: the port's fields carry no falsy_value_label (Python skips the
    // None value from the description anyway)

    // -- group_expand --------------------------------------------------------------------
    // dropped parameter; the Python default applies (`bool(self.group_expand)`)
    desc_put!("group_expand", Some(Value::Bool(false)));

    // -- groupable -------------------------------------------------------------------------
    if matches!(field.ty, crate::fields::FieldType::Binary | crate::fields::FieldType::Image) {
        // fields_binary.py:50: binary fields are never groupable
        desc_put!("groupable", Some(Value::Bool(crate::fields_binary::description_groupable(field))));
    } else if shortcut {
        desc_put!("groupable", Some(Value::Bool(true)));
    } else if wanted("groupable") {
        // the base `_description_groupable` (fields.py:1050)
        desc_put!("groupable", Some(description_groupable(field, model).await?));
    }

    // -- groups -------------------------------------------------------------------------------
    match &field.groups {
        Some(GroupsSpec::XmlIds(xmlids)) => desc_put!("groups", Some(Value::from(xmlids.as_str()))),
        Some(GroupsSpec::Method(MethodSpec::Static(value))) => desc_put!("groups", Some(value.clone())),
        Some(GroupsSpec::Method(MethodSpec::Name(name))) => {
            if wanted("groups") {
                let ret = model.call(name, &[], &Object::new()).await?;
                let value = match ret {
                    Ret::Value(value) => value,
                    _ => return Err(OdooError::internal(format!("groups method {name:?} did not return a value"))),
                };
                desc_put!("groups", Some(value));
            }
        }
        Some(GroupsSpec::Method(MethodSpec::Closure(func))) => {
            if wanted("groups") {
                // the closure form has the full method calling convention
                let chain = Arc::new(crate::model_class::MethodChain::from_methods(Vec::new()));
                let mut cx = crate::method::MethodCtx::new(chain, 0);
                let value = match func(model, &[], &Object::new(), &mut cx).await? {
                    Ret::Value(value) => value,
                    _ => return Err(OdooError::internal("groups method did not return a value")),
                };
                desc_put!("groups", Some(value));
            }
        }
        Some(GroupsSpec::Method(MethodSpec::Default(func))) => {
            if wanted("groups") {
                desc_put!("groups", Some(func(model).await?));
            }
        }
        None => {}
    }

    // -- help ------------------------------------------------------------------------------
    // Python: `if self.help and env.lang:` — translated through ir.model.fields
    if let Some(help) = field.help.as_ref().filter(|help| !help.is_empty()) {
        if env.lang().await?.is_some() {
            if wanted("help") {
                let kwargs = vals! {"field_name": Value::from(field.name.as_str())};
                let ret = env
                    .model("ir.model.fields")
                    .call("get_field_help", &[Value::from(field.model_name.as_str())], &kwargs)
                    .await?;
                let field_help = match ret {
                    Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
                    _ => Object::new(),
                };
                let help = field_help
                    .get(&field.name)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| help.clone());
                desc_put!("help", Some(Value::from(help)));
            }
        } else {
            desc_put!("help", Some(Value::from(help.as_str())));
        }
    }

    // -- manual ------------------------------------------------------------------------------
    desc_put!("manual", Some(Value::from(field.manual)));

    // -- currency_field (monetary fields) -------------------------------------------------------
    if field.ty == crate::fields::FieldType::Monetary && wanted("currency_field") {
        desc_put!(
            "currency_field",
            crate::fields_numeric::monetary_description_currency_field(field, model).map(Value::from)
        );
    }

    // -- name -------------------------------------------------------------------------------------
    desc_put!("name", Some(Value::from(field.name.as_str())));

    // -- readonly / required ------------------------------------------------------------------------
    desc_put!("readonly", Some(Value::from(field.readonly == Some(true))));
    desc_put!("required", Some(Value::from(field.required == Some(true))));

    // -- related -------------------------------------------------------------------------------------
    desc_put!("related", field.related.clone().map(Value::from));

    // -- sanitize* / strip* (html fields) ----------------------------------------------------------------
    if field.ty == crate::fields::FieldType::Html {
        let (sanitize, _sanitize_overridable, sanitize_tags, sanitize_attributes, sanitize_style, _sanitize_form, _sanitize_conditional_comments, _output_method, strip_style, strip_classes) =
            crate::fields_textual::html_sanitize_opts(field);
        desc_put!("sanitize", Some(Value::from(sanitize)));
        desc_put!("sanitize_attributes", Some(Value::from(sanitize_attributes)));
        desc_put!("sanitize_style", Some(Value::from(sanitize_style)));
        desc_put!("sanitize_tags", Some(Value::from(sanitize_tags)));
        desc_put!("strip_classes", Some(Value::from(strip_classes)));
        desc_put!("strip_style", Some(Value::from(strip_style)));
    }

    // -- searchable ---------------------------------------------------------------------------------------
    // Python: `bool(self.store or self.search or self.compute_sql)`; the port
    // has no compute_sql (dropped with the SQL-computed fields)
    desc_put!("searchable", Some(Value::from(field.store.unwrap_or(true) || field.search.is_some())));

    // -- selection (selection fields) -------------------------------------------------------------------------
    if field.ty == crate::fields::FieldType::Selection && wanted("selection") {
        let pairs = crate::fields_selection::selection_description_selection(field, model).await?;
        desc_put!(
            "selection",
            Some(Value::from_vec(
                pairs
                    .into_iter()
                    .map(|(value, label)| Value::Tuple(vec![Value::from(value), Value::from(label)]))
                    .collect::<Vec<_>>()
            ))
        );
    }

    // -- size / trim (char fields) --------------------------------------------------------------------------------
    if field.ty == crate::fields::FieldType::Char {
        desc_put!("size", crate::fields_textual::char_description_size(field).map(Value::from));
        desc_put!("trim", Some(Value::from(crate::fields_textual::char_description_trim(field))));
    }

    // -- sortable ----------------------------------------------------------------------------------------------------
    if matches!(field.ty, crate::fields::FieldType::Binary | crate::fields::FieldType::Image) {
        // fields_binary.py:53: attached binary fields are never sortable
        desc_put!("sortable", Some(Value::Bool(crate::fields_binary::description_sortable(field))));
    } else if shortcut {
        desc_put!("sortable", Some(Value::Bool(true)));
    } else if wanted("sortable") {
        // Python (fields.py:1033): the probe
        // `model._order_field_to_sql(query.table, self.name, SQL(), SQL())`
        // — the landed `_order_field_to_sql` still panics on the
        // `Query._order_groupby` bookkeeping (query.rs, unit orm-domain), so
        // the try/except of the probe cannot run yet
        todo!("TODO(port): models.py:1033 sortable probe needs the Query._order_groupby accessors (query.rs, unit orm-domain)")
    }

    // -- store --------------------------------------------------------------------------------------------------------
    // Python: `property(attrgetter('store'))`, always a resolved boolean
    desc_put!("store", Some(Value::from(field.store.unwrap_or(true))));

    // -- string ----------------------------------------------------------------------------------------------------------
    // Python: `if self.string and env.lang:` — translated through ir.model.fields
    if let Some(string) = field.string.as_ref().filter(|string| !string.is_empty()) {
        if env.lang().await?.is_some() {
            if wanted("string") {
                let kwargs = vals! {"field_name": Value::from(field.name.as_str())};
                let ret = env
                    .model("ir.model.fields")
                    .call("get_field_string", &[Value::from(field.model_name.as_str())], &kwargs)
                    .await?;
                let field_string = match ret {
                    Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
                    _ => Object::new(),
                };
                let string = field_string
                    .get(&field.name)
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| string.clone());
                desc_put!("string", Some(Value::from(string)));
            }
        } else {
            desc_put!("string", Some(Value::from(string.as_str())));
        }
    }

    // -- translate (string fields) ----------------------------------------------------------------------------------------
    if field.is_translated()
        || matches!(&field.args, FieldArgs::Char { .. } | FieldArgs::Text { .. } | FieldArgs::Html { .. })
    {
        desc_put!("translate", Some(Value::from(crate::fields_textual::base_string_description_translate(field))));
    }

    // -- type ---------------------------------------------------------------------------------------------------------------
    desc_put!("type", Some(Value::from(field.ty.python_name())));

    Ok(desc)
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `fields_get(allfields=None, attributes=None)` (models.py:2677).
    pub async fn fields_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allfields: Option<Vec<String>> = p.opt("allfields")?;
        let attributes: Option<Vec<String>> = p.opt("attributes")?;
        p.done()?;
        let res = recs.fields_get(allfields.as_deref(), attributes.as_deref()).await?;
        Ok(Ret::Value(Value::Object(res)))
    }

    /// `has_field_access(field, operation)` (models.py:2703). Deviation: a
    /// `Field` object cannot travel through `call` (contract §13), the
    /// registered form takes the field *name*.
    pub async fn has_field_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        let operation: String = p.get("operation", "read".to_string())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        let allowed = recs.has_field_access(field, &operation).await?;
        Ok(Ret::Value(Value::from(allowed)))
    }

    /// `_has_field_access(field, operation)` (models.py:2722); the field is
    /// given by name (see [`has_field_access`]).
    #[allow(non_snake_case)]
    pub async fn _has_field_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        let operation: String = p.get("operation", "read".to_string())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        let allowed = recs._has_field_access(field, &operation).await?;
        Ok(Ret::Value(Value::from(allowed)))
    }

    /// `check_field_access(field, operation)` (models.py:2737); the field is
    /// given by name (see [`has_field_access`]).
    pub async fn check_field_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        let operation: String = p.get("operation", "read".to_string())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        recs.check_field_access(field, &operation).await?;
        Ok(Ret::None)
    }

    /// `_check_field_access(field, operation)` (models.py:2794): deprecated
    /// since 20.0, use `check_field_access`.
    #[allow(non_snake_case)]
    pub async fn _check_field_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        let operation: String = p.get("operation", "read".to_string())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        recs._check_field_access(field, &operation).await?;
        Ok(Ret::None)
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("fields_get", fields_get).model(),
        Method::new("has_field_access", has_field_access).model(),
        Method::new("_has_field_access", _has_field_access).model(),
        Method::new("check_field_access", check_field_access).model(),
        Method::new("_check_field_access", _check_field_access).model(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::identifiers::Id;
    use crate::method::MethodCtx;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains on a class, plus the given extras —
    /// most-derived first, like the registry composition (the extras stand
    /// for the overrides this fixture provides).
    fn install_base_methods_with(mut class: ModelClass, extras: &[(&'static str, crate::method::MethodFn)]) -> ModelClass {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for (name, func) in extras {
            chains.entry(name.to_string()).or_default().push(Method::new(name, *func));
        }
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// A registry with `res.partner(name, secret, forbidden, state,
    /// company_id, rate)`, `res.users(has_groups, _has_group)`,
    /// `res.groups(name)`, `ir.model(_get, name)` and `ir.model.fields(
    /// get_field_string, get_field_help, get_field_selection)`, with the base
    /// method chains installed. The user `2` is in no group.
    fn test_env(su: bool) -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db_access", Vec::new());

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").string("Name")));
        class.fields.insert(
            "secret".into(),
            defined("res.partner", FieldDef::char("secret").string("Secret").groups("base.group_secret")),
        );
        class.fields.insert(
            "forbidden".into(),
            defined("res.partner", FieldDef::char("forbidden").string("Forbidden").groups(NO_ACCESS)),
        );
        class.fields.insert(
            "state".into(),
            defined(
                "res.partner",
                FieldDef::selection(
                    "state",
                    crate::fields::SelectionSpec::Static(vec![
                        ("draft".to_string(), "Draft".to_string()),
                        ("done".to_string(), "Done".to_string()),
                    ]),
                )
                .string("State"),
            ),
        );
        class.fields.insert(
            "company_id".into(),
            defined("res.partner", FieldDef::many2one("company_id", "res.company").string("Company")),
        );
        class.fields.insert(
            "rate".into(),
            defined("res.partner", FieldDef::float("rate").string("Rate").digits((16, 2))),
        );
        class.fields.insert(
            "description".into(),
            defined(
                "res.partner",
                // a non-stored computed field, for the heavy description paths
                FieldDef::char("description").string("Description").compute("_compute_description"),
            ),
        );
        let class = Arc::new(install_base_methods_with(class, &[("_compute_description", dummy_compute)]));
        registry.set_model("res.partner", Arc::clone(&class));

        // res.users: the `has_groups` / `_has_group` the checks call through
        // the environment
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        users.fields.insert("name".into(), defined("res.users", FieldDef::char("name")));
        registry.set_model("res.users", Arc::new(install_base_methods_with(users, &[
            ("has_groups", user_has_groups),
            ("_has_group", user_has_group),
        ])));

        // res.groups with a `name`
        let mut groups = ModelClass::new("res.groups", ModelMeta::new("res.groups"));
        groups.fields.insert("id".into(), defined("res.groups", FieldDef::id()));
        groups.fields.insert("name".into(), defined("res.groups", FieldDef::char("name")));
        registry.set_model("res.groups", Arc::new(install_base_methods_with(groups, &[])));

        // ir.model._get gives the model description
        let mut ir_model = ModelClass::new("ir.model", ModelMeta::new("ir.model"));
        ir_model.fields.insert("id".into(), defined("ir.model", FieldDef::id()));
        ir_model.fields.insert("name".into(), defined("ir.model", FieldDef::char("name")));
        ir_model.fields.insert("model".into(), defined("ir.model", FieldDef::char("model")));
        registry.set_model("ir.model", Arc::new(install_base_methods_with(ir_model, &[("_get", ir_model_get)])));

        // the comodel of company_id
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        company.fields.insert("name".into(), defined("res.company", FieldDef::char("name")));
        registry.set_model("res.company", Arc::new(install_base_methods_with(company, &[])));

        // ir.model.fields: the translations of labels and selections (empty)
        let mut ir_fields = ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields"));
        ir_fields.fields.insert("id".into(), defined("ir.model.fields", FieldDef::id()));
        registry.set_model("ir.model.fields", Arc::new(install_base_methods_with(ir_fields, &[
            ("get_field_string", empty_object),
            ("get_field_help", empty_object),
            ("get_field_selection", empty_object),
        ])));

        let env = Environment::detached_as(Arc::new(registry), 2, su);
        // the `name` read of ir.model passes through `field_get`, whose field
        // access call site is a todo for the integrated crate: memoize it,
        // like a previous check would have
        env.memoize_field_access(crate::fields::field_key("ir.model", "name"));
        env.memoize_field_access(crate::fields::field_key("res.users", "name"));
        env.memoize_field_access(crate::fields::field_key("res.groups", "name"));
        // cache the values the dummy methods read
        futures::executor::block_on(async {
            let user = env.model("res.users").browse(vec![Id::Db(2)]);
            user.env()
                .cache()
                .set(&user, &user.class().get_field("name").unwrap().clone(), v!("Tester"), false)
                .await
                .unwrap();
            let group = env.model("res.groups").browse(vec![Id::Db(1)]);
            group
                .env()
                .cache()
                .set(&group, &group.class().get_field("name").unwrap().clone(), v!("Secret Group"), false)
                .await
                .unwrap();
            let model = env.model("ir.model").browse(vec![Id::Db(1)]);
            model
                .env()
                .cache()
                .set(&model, &model.class().get_field("name").unwrap().clone(), v!("Contact"), false)
                .await
                .unwrap();
        });
        (env, class)
    }

    /// A dummy compute method (the compute machinery belongs to the field
    /// units); never called by these tests.
    fn dummy_compute<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> crate::method::BoxedMethod<'a>
    {
        Box::pin(async { Ok(Ret::None) })
    }

    // `has_groups(xmlids)`: the test user is in no group, unless the context
    // says otherwise (`test_groups`).
    crate::method! {
        async fn user_has_groups(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let granted = recs.env().context().get("test_groups").is_some_and(Value::is_truthy);
            Ok(Ret::Value(Value::from(granted)))
        }

        async fn user_has_group(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let granted = recs.env().context().get("test_group_no_one").is_some_and(Value::is_truthy);
            Ok(Ret::Value(Value::from(granted)))
        }

        async fn ir_model_get(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Records(recs.model("ir.model").browse(vec![Id::Db(1)])))
        }

        async fn empty_object(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Object(Object::new())))
        }
    }

    #[tokio::test]
    async fn test_has_field_access_superuser_and_groups() {
        // superuser mode: everything is allowed, even the NO_ACCESS fields
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        for name in ["name", "secret", "forbidden"] {
            let field = recs.class().get_field(name).unwrap();
            assert!(recs.has_field_access(field, "read").await.unwrap(), "{name}");
            assert!(recs.has_field_access(field, "write").await.unwrap(), "{name}");
        }
    }

    #[tokio::test]
    async fn test_has_field_access_without_groups() {
        let (env, class) = test_env(false);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // a field without groups: allowed, and memoized on read
        let field = recs.class().get_field("name").unwrap();
        assert!(recs.has_field_access(field, "read").await.unwrap());
        let key = field_key(&field.model_name, &field.name);
        assert!(recs.env().is_field_access_memoized(&key));
        // the write check is not memoized but allowed
        assert!(recs.has_field_access(field, "write").await.unwrap());
        // the registered form takes the field name
        let ret = recs.call("has_field_access", &[v!("name"), v!("read")], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(Value::Bool(true))));
    }

    #[tokio::test]
    async fn test_has_field_access_denied() {
        let (env, class) = test_env(false);
        // the test user is in no group (see the has_groups dummy)
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // a groups-restricted field: denied
        let field = recs.class().get_field("secret").unwrap();
        assert!(!recs.has_field_access(field, "read").await.unwrap());
        // a NO_ACCESS field: always denied outside superuser mode
        let field = recs.class().get_field("forbidden").unwrap();
        assert!(!recs.has_field_access(field, "read").await.unwrap());
        assert!(!recs.has_field_access(field, "write").await.unwrap());
        // the registered form too
        let ret = recs.call("has_field_access", &[v!("secret"), v!("read")], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(Value::Bool(false))));
    }

    #[tokio::test]
    async fn test_check_field_access_allowed_and_memoized() {
        let (env, class) = test_env(false);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let field = recs.class().get_field("name").unwrap();
        recs.check_field_access(field, "read").await.unwrap();
        recs._check_field_access(field, "read").await.unwrap();
        // the read check was memoized
        let key = field_key(&field.model_name, &field.name);
        assert!(recs.env().is_field_access_memoized(&key));
        // the registered form takes the field name
        recs.call("check_field_access", &[v!("name"), v!("read")], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_check_field_access_raises_access_error() {
        let (env, class) = test_env(false);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let field = recs.class().get_field("secret").unwrap();
        let err = recs.check_field_access(field, "read").await.unwrap_err();
        assert!(err.is_user_error(), "an AccessError is a user error: {err}");
        let message = err.to_string();
        assert!(message.contains("You do not have enough rights to access the field \"secret\""), "{message}");
        assert!(message.contains("on Contact (res.partner)"), "{message}");
        assert!(message.contains("Operation: read"), "{message}");
        // the same through the registered form
        let err = recs.call("check_field_access", &[v!("secret"), v!("read")], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("secret"), "{err}");
    }

    #[tokio::test]
    async fn test_fields_get_description_keys() {
        // the superuser sees every requested field; the non-stored computed
        // field is left out of the request because its sortability is a todo
        // (see the test below)
        let (env, class) = test_env(true);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let wanted: Vec<String> = ["id", "name", "secret", "forbidden", "state", "company_id", "rate"]
            .iter()
            .map(|name| name.to_string())
            .collect();
        let res = recs.fields_get(Some(&wanted), None).await.unwrap();
        for name in ["id", "name", "secret", "forbidden", "state", "company_id", "rate"] {
            assert!(res.contains_key(name), "missing {name} in {res:?}");
        }
        assert!(!res.contains_key("description"), "{res:?}");
        // the description keys of a plain char field — `aggregator` is None
        // for a plain char, and Python skips the None values
        let name_desc = res.get("name").unwrap().as_object().unwrap();
        for key in [
            "change_default", "company_dependent", "default_export_compatible", "depends", "exportable",
            "group_expand", "groupable", "manual", "name", "readonly", "required", "searchable", "sortable", "store",
            "string", "translate", "trim", "type",
        ] {
            assert!(name_desc.contains_key(key), "missing {key} in {name_desc:?}");
        }
        assert!(!name_desc.contains_key("aggregator"), "{name_desc:?}");
        assert_eq!(name_desc.get("name").and_then(Value::as_str), Some("name"));
        assert_eq!(name_desc.get("type").and_then(Value::as_str), Some("char"));
        assert_eq!(name_desc.get("string").and_then(Value::as_str), Some("Name"));
        assert_eq!(name_desc.get("store").map(Value::is_truthy), Some(true));
        assert_eq!(name_desc.get("searchable").map(Value::is_truthy), Some(true));
        assert_eq!(name_desc.get("sortable").map(Value::is_truthy), Some(true));
        assert_eq!(name_desc.get("groupable").map(Value::is_truthy), Some(true));
        assert_eq!(name_desc.get("readonly").map(Value::is_truthy), Some(false));
        // the id field: stored column (fields_misc.py:88-97), searchable,
        // sortable and groupable like Python's, but never prefetched; its
        // Python type is 'integer' (fields_misc.py:91)
        let id_desc = res.get("id").unwrap().as_object().unwrap();
        assert_eq!(id_desc.get("type").and_then(Value::as_str), Some("integer"));
        assert_eq!(id_desc.get("string").and_then(Value::as_str), Some("ID"));
        assert_eq!(id_desc.get("readonly").map(Value::is_truthy), Some(true));
        assert_eq!(id_desc.get("searchable").map(Value::is_truthy), Some(true));
        assert_eq!(id_desc.get("sortable").map(Value::is_truthy), Some(true));
        assert_eq!(id_desc.get("groupable").map(Value::is_truthy), Some(true));
        // a selection field carries its selection
        let state_desc = res.get("state").unwrap().as_object().unwrap();
        let selection = state_desc.get("selection").unwrap().as_slice().unwrap();
        assert_eq!(selection.len(), 2);
        assert_eq!(selection[0].as_slice().unwrap()[0].as_str(), Some("draft"));
        assert_eq!(selection[1].as_slice().unwrap()[1].as_str(), Some("Done"));
        // a many2one carries its relation
        let company_desc = res.get("company_id").unwrap().as_object().unwrap();
        assert_eq!(company_desc.get("relation").and_then(Value::as_str), Some("res.company"));
        assert_eq!(company_desc.get("type").and_then(Value::as_str), Some("many2one"));
        // a float with a digits pair
        let rate_desc = res.get("rate").unwrap().as_object().unwrap();
        let digits = rate_desc.get("digits").unwrap().as_slice().unwrap();
        assert_eq!(digits[0].as_i64(), Some(16));
        assert_eq!(digits[1].as_i64(), Some(2));
        // the groups attribute is described
        let secret_desc = res.get("secret").unwrap().as_object().unwrap();
        assert_eq!(secret_desc.get("groups").and_then(Value::as_str), Some("base.group_secret"));
    }

    #[tokio::test]
    async fn test_fields_get_excludes_inaccessible_fields() {
        // without superuser mode, the fields the user cannot read are skipped;
        // the non-stored computed field is left out of the request because its
        // sortability is a todo (see the test below)
        let (env, class) = test_env(false);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let wanted: Vec<String> = ["name", "secret", "forbidden"].iter().map(|name| name.to_string()).collect();
        let res = recs.fields_get(Some(&wanted), None).await.unwrap();
        assert!(res.contains_key("name"), "{res:?}");
        assert!(!res.contains_key("secret"), "a groups-restricted field is skipped: {res:?}");
        assert!(!res.contains_key("forbidden"), "a NO_ACCESS field is skipped: {res:?}");
        // the registered form too
        let ret = recs.call("fields_get", &[Value::from_vec(wanted)], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert!(value.get("secret").is_none());
    }

    #[tokio::test]
    async fn test_fields_get_attributes_filter() {
        let (env, class) = test_env(false);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        let res = recs
            .fields_get(Some(&["name".to_string()]), Some(&["name".to_string(), "type".to_string()]))
            .await
            .unwrap();
        assert_eq!(res.len(), 1);
        let desc = res.get("name").unwrap().as_object().unwrap();
        assert_eq!(desc.get("name").and_then(Value::as_str), Some("name"));
        assert_eq!(desc.get("type").and_then(Value::as_str), Some("char"));
        assert!(!desc.contains_key("string"), "{desc:?}");
        // the usage of `read()`: `attributes=()` gives empty descriptions
        let res = recs.fields_get(None, Some(&[])).await.unwrap();
        for (_, desc) in &res {
            assert!(desc.as_object().unwrap().is_empty(), "{desc:?}");
        }
    }

    /// The monetary aggregator needs the read-group machinery
    /// (fields_numeric.py:213, unit orm-search) — a `todo!`, which panics.
    /// The monetary field is added here only, because every full
    /// `fields_get` would otherwise stop on it.
    #[tokio::test]
    #[should_panic(expected = "uses model._as_query/_read_group_select (unit orm-search)")]
    async fn test_fields_get_monetary_aggregator_needs_read_group() {
        let (env, class) = test_env(false);
        let mut class = (*class).clone();
        let mut amount = crate::fields::FieldDef::monetary("amount", "company_id").string("Amount").store(true);
        amount.setup_attrs("res.partner", "amount");
        class.fields.insert("amount".into(), amount);
        let class = Arc::new(install_base_methods_with(class, &[]));
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        recs.fields_get(None, Some(&["aggregator".to_string()])).await.unwrap();
    }

    /// A non-stored field's sortability needs the `_order_field_to_sql` probe
    /// (models.py:1033), which bottoms out in the `Query._order_groupby`
    /// bookkeeping of `query.rs` (unit orm-domain) — the `todo!` panics. The
    /// `display_name` of the fixture is a non-stored computed field.
    #[tokio::test]
    #[should_panic(expected = "Query._order_groupby accessors")]
    async fn test_fields_get_non_stored_sortable_needs_search() {
        let (env, class) = test_env(false);
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.fields_get(None, Some(&["sortable".to_string()])).await.unwrap();
    }

    /// A non-stored field's groupability runs the `_read_group_groupby` probe
    /// (fields.py:1050, landed): the fixture model uses the base
    /// implementation, and the probe of a non-stored field fails (not stored).
    #[tokio::test]
    async fn test_fields_get_non_stored_groupable() {
        let (env, class) = test_env(false);
        let mut class = (*class).clone();
        // a stored column field gets the shortcut (`groupable = True`); an
        // explicitly non-stored one goes through the probe
        let mut note = crate::fields::FieldDef::char("note").string("Note").store(false);
        note.setup_attrs("res.partner", "note");
        class.fields.insert("note".into(), note);
        let class = Arc::new(install_base_methods_with(class, &[]));
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let res = recs.fields_get(None, Some(&["groupable".to_string()])).await.unwrap();
        let desc = res.get("name").and_then(Value::as_object).expect("the name description");
        assert_eq!(desc.get("groupable"), Some(&Value::Bool(true)), "{desc:?}");
        let desc = res.get("note").and_then(Value::as_object).expect("the note description");
        // the base `_read_group_groupby` of the fixture model refuses it
        // (the many2many edge case excepted)
        assert_eq!(desc.get("groupable"), Some(&Value::Bool(false)), "{desc:?}");
    }
}
