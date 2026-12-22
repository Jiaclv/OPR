//! Port of `odoo/addons/base/models/ir_model.py` lines 1317-1648: display name,
//! registry reflection, manual field data and the translation helpers of
//! `IrModelFields` (unit base-ir-model-fields).

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::fields::{FieldArgs, FieldDef, GroupsSpec, MethodSpec, TranslateSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::safe_eval::expr_eval;

use super::crud::get_ids_impl;

use super::{ret_records, ret_value};

/// The `translate` parameter of a string field, if any.
fn field_translate_spec(field: &FieldDef) -> Option<&TranslateSpec> {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            translate.as_ref()
        }
        _ => None,
    }
}

/// `FIELD_TRANSLATE` (tools/translate.py:102) read backwards: the column value
/// for the orm `field.translate` -- `None` for `False`, `'standard'` for `True`
/// and the function name for a callable (the port cannot tell
/// `xml_translate` from `html_translate`; both map to `'html_translate'`).
fn translate_to_column(field: &FieldDef) -> Value {
    match field_translate_spec(field) {
        Some(TranslateSpec::Bool(true)) => v!("standard"),
        Some(TranslateSpec::Callable(_)) => v!("html_translate"),
        _ => Value::Null,
    }
}

/// Python `bool(field.attr)` for the `Option<bool>` field attributes.
fn opt_bool(value: Option<bool>) -> Value {
    Value::from(value == Some(true))
}

// ---------------------------------------------------------------------------
// display_name (ir_model.py:1318-1325).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_display_name()` (ir_model.py:1318).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for field in recs.iter() {
            if recs.env().context().get("hide_model").is_some_and(Value::is_truthy) {
                let description = field.get("field_description").await?;
                field.set("display_name", description).await?;
                continue;
            }
            let field_model = field.get("model").await?;
            let ret = recs.model("ir.model").call("_get", &[field_model], &Object::new()).await?;
            let model = ret_records(ret, "_get")?;
            let model_string = model.get("name").await?.to_string();
            let description = field.get("field_description").await?.to_string();
            field.set("display_name", format!("{description} ({model_string})")).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// _reflect_field_params (ir_model.py:1327-1365).
// ---------------------------------------------------------------------------

/// The body of `_reflect_field_params()`: the values to write to the database
/// for the given field definition.
pub(crate) fn reflect_field_params_impl(field: &FieldDef, model_id: i64) -> OdooResult<Object> {
    let mut row = Object::new();
    row.insert("model_id".to_string(), Value::from(model_id));
    row.insert("model".to_string(), Value::from(field.model_name.as_str()));
    row.insert("name".to_string(), Value::from(field.name.as_str()));
    row.insert(
        "field_description".to_string(),
        Value::from(field.string.clone().unwrap_or_else(|| field.name.clone())),
    );
    row.insert(
        "help".to_string(),
        match field.help.clone() {
            Some(help) if !help.is_empty() => Value::from(help),
            _ => Value::Null,
        },
    );
    row.insert("ttype".to_string(), Value::from(field.ty.python_name()));
    row.insert("state".to_string(), if field.manual { v!("manual") } else { v!("base") });
    row.insert(
        "relation".to_string(),
        if field.ty.is_relational() {
            field.args.comodel().map(|comodel| Value::from(comodel)).unwrap_or(Value::Null)
        } else {
            Value::Null
        },
    );
    row.insert(
        "index".to_string(),
        match field.index {
            Some(odoo_orm::fields::IndexSpec::BTree) => v!("btree"),
            Some(odoo_orm::fields::IndexSpec::BTreeNotNull) => v!("btree_not_null"),
            Some(odoo_orm::fields::IndexSpec::Trigram) => v!("trigram"),
            _ => Value::Null,
        },
    );
    row.insert("store".to_string(), Value::from(field.store == Some(true)));
    row.insert("copied".to_string(), Value::from(field.copy == Some(true)));
    row.insert(
        "on_delete".to_string(),
        match (&field.args, field.ty) {
            (FieldArgs::Many2one { ondelete, .. }, _) => {
                ondelete.clone().map(Value::from).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        },
    );
    row.insert(
        "related".to_string(),
        field.related.clone().map(Value::from).unwrap_or(Value::Null),
    );
    row.insert("readonly".to_string(), opt_bool(field.readonly));
    row.insert("required".to_string(), opt_bool(field.required));
    row.insert(
        "selectable".to_string(),
        Value::from(field.search.is_some() || field.store == Some(true)),
    );
    row.insert(
        "size".to_string(),
        match &field.args {
            FieldArgs::Char { size, .. } => size.map(Value::from).unwrap_or(Value::Null),
            _ => Value::Null,
        },
    );
    row.insert("translate".to_string(), translate_to_column(field));
    row.insert("company_dependent".to_string(), Value::from(field.company_dependent));
    row.insert(
        "relation_field".to_string(),
        match &field.args {
            FieldArgs::One2many { inverse_name, .. } => {
                inverse_name.clone().map(Value::from).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        },
    );
    row.insert(
        "relation_model_field".to_string(),
        match &field.args {
            FieldArgs::Many2oneReference { model_field } => {
                model_field.clone().map(Value::from).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        },
    );
    let (relation_table, column1, column2) = match &field.args {
        FieldArgs::Many2many { relation, column1, column2, .. } => (relation, column1, column2),
        _ => (&None, &None, &None),
    };
    row.insert("relation_table".to_string(), relation_table.clone().map(Value::from).unwrap_or(Value::Null));
    row.insert("column1".to_string(), column1.clone().map(Value::from).unwrap_or(Value::Null));
    row.insert("column2".to_string(), column2.clone().map(Value::from).unwrap_or(Value::Null));
    row.insert(
        "currency_field".to_string(),
        match &field.args {
            FieldArgs::Monetary { currency_field } => {
                currency_field.clone().map(Value::from).unwrap_or(Value::Null)
            }
            _ => Value::Null,
        },
    );
    // html sanitization attributes (useless for other fields)
    for (name, value) in [
        ("sanitize", sanitize_value(&field.args, |args| match args {
            FieldArgs::Html { sanitize, .. } => sanitize.as_ref(),
            _ => None,
        })),
        ("sanitize_overridable", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { sanitize_overridable, .. } => *sanitize_overridable,
            _ => None,
        })),
        ("sanitize_tags", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { sanitize_tags, .. } => *sanitize_tags,
            _ => None,
        })),
        ("sanitize_attributes", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { sanitize_attributes, .. } => *sanitize_attributes,
            _ => None,
        })),
        ("sanitize_style", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { sanitize_style, .. } => *sanitize_style,
            _ => None,
        })),
        ("sanitize_form", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { sanitize_form, .. } => *sanitize_form,
            _ => None,
        })),
        ("strip_style", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { strip_style, .. } => *strip_style,
            _ => None,
        })),
        ("strip_classes", sanitize_bool(&field.args, |args| match args {
            FieldArgs::Html { strip_classes, .. } => *strip_classes,
            _ => None,
        })),
    ] {
        row.insert(format!("{name}"), value);
    }
    Ok(row)
}

/// Python: `field.sanitize if field.type == 'html' else None` -- the value of an
/// html sanitize parameter (`SanitizeSpec`), `None` for the other field types.
fn sanitize_value(args: &FieldArgs, get: impl Fn(&FieldArgs) -> Option<&odoo_orm::fields::SanitizeSpec>) -> Value {
    match get(args) {
        Some(odoo_orm::fields::SanitizeSpec::Bool(b)) => Value::from(*b),
        Some(odoo_orm::fields::SanitizeSpec::EmailOutgoing) => v!("email_outgoing"),
        None => Value::Null,
    }
}

/// Python: `field.<attr> if field.type == 'html' else None` -- the value of a
/// boolean html parameter, `None` for the other field types.
fn sanitize_bool(args: &FieldArgs, get: impl Fn(&FieldArgs) -> Option<bool>) -> Value {
    match get(args) {
        Some(b) => Value::from(b),
        None => Value::Null,
    }
}

odoo_orm::method! {
    /// `_reflect_field_params(field, model_id)` (ir_model.py:1327): return the
    /// values to write to the database for the given field.
    ///
    /// Deviation: a `FieldDef` cannot travel in a `Value` (contract §14), so
    /// ``field`` is given as the Python string form of the field,
    /// `"model.field"`; the definition is looked up in the registry.
    pub async fn _reflect_field_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let model_id: i64 = p.get("model_id", 0)?;
        p.done()?;
        // Python `str(field)` is `model.field`; the model name may itself
        // contain dots, so the longest known-model prefix wins
        let registry = recs.env().registry();
        let mut split = None;
        // the last (rightmost) known-model prefix wins
        for (index, _) in field.match_indices('.').collect::<Vec<_>>() {
            if registry.contains(&field[..index]) {
                split = Some((field[..index].to_string(), field[index + 1..].to_string()));
            }
        }
        let Some((model_name, field_name)) = split else {
            return Err(OdooError::internal(format!(
                "no model of the registry matches the field {field:?}"
            )));
        };
        let class = registry.get_model(&model_name)?;
        let field = class.get_field(&field_name)?;
        Ok(Ret::Value(reflect_field_params_impl(field, model_id)?.into()))
    }
}

// ---------------------------------------------------------------------------
// _reflect_fields (ir_model.py:1367-1417).
// ---------------------------------------------------------------------------

/// The body of `_reflect_fields()`: reflect the fields of the given models.
pub(crate) async fn reflect_fields_impl(recs: &Records, model_names: &[String]) -> OdooResult<Ret> {
    let registry = recs.env().registry();
    for model_name in model_names {
        let class = registry.get_model(model_name)?;
        let mut by_label: Vec<(String, &FieldDef)> = Vec::new();
        for field in class.fields.values() {
            let label = field.string.clone().unwrap_or_default();
            if let Some((_, other)) = by_label.iter().find(|(seen, _)| *seen == label) {
                // Python logs `field._module`, which the port's fields do not
                // carry; the model's defining modules are logged instead
                log::warn!(
                    target: "odoo.addons.base.models.ir_model",
                    "Two fields ({}, {}) of {} have the same label: {}. [Modules: {} and {}]",
                    field.name,
                    other.name,
                    model_name,
                    label,
                    class.modules.join(", "),
                    class.modules.join(", "),
                );
            } else {
                by_label.push((label, field));
            }
        }
    }

    // determine expected and existing rows
    let mut rows: Vec<Object> = Vec::new();
    for model_name in model_names {
        let ret = recs
            .model("ir.model")
            .call("_get_id", &[Value::from(model_name.as_str())], &Object::new())
            .await?;
        let model_id = ret_value(ret, "_get_id")?.to_i64().unwrap_or_default();
        let class = registry.get_model(model_name)?;
        for field in class.fields.values() {
            rows.push(reflect_field_params_impl(field, model_id)?);
        }
    }
    if rows.is_empty() {
        return Ok(Ret::None);
    }
    // Python: `cols = list(unique(['model', 'name'] + list(rows[0])))`
    let mut cols: Vec<String> = vec!["model".to_string(), "name".to_string()];
    for key in rows[0].keys() {
        if !cols.contains(key) {
            cols.push(key.clone());
        }
    }
    let expected: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| cols.iter().map(|col| row.get(col).cloned().unwrap_or(Value::Null)).collect())
        .collect();

    let mut field_ids: Vec<((String, String), Value)> = Vec::new(); // {(model, name): id}
    let mut existing: HashMap<(String, String), Vec<Value>> = HashMap::new();
    // Python: `for row in select_en(self, ['id'] + cols, model_names)`
    let mut cols_with_id: Vec<&str> = vec!["id"];
    cols_with_id.extend(cols.iter().map(String::as_str));
    for row in select_en_stub(recs, &cols_with_id, model_names).await? {
        let key = (
            row.get(1).map(Value::to_string).unwrap_or_default(),
            row.get(2).map(Value::to_string).unwrap_or_default(),
        );
        field_ids.push((key.clone(), row.first().cloned().unwrap_or(Value::Null)));
        existing.insert(key, row[1..].to_vec());
    }

    // create or update rows
    // Python: `rows = [row for row in expected if existing.get(row[:2]) != row]`
    let mut rows_to_write: Vec<Vec<Value>> = Vec::new();
    for row in &expected {
        let key = (row[0].to_string(), row[1].to_string());
        let matches_existing = existing.get(&key).map(|existing_row| {
            existing_row.len() == row.len() && existing_row.iter().zip(row).all(|(a, b)| a.py_eq(b))
        });
        if !matches_existing.unwrap_or(false) {
            rows_to_write.push(row.clone());
        }
    }
    if !rows_to_write.is_empty() {
        // Python: `ids = upsert_en(self, cols, rows, ['model', 'name'])`
        let ids = upsert_en_stub(recs, &cols.iter().map(String::as_str).collect::<Vec<_>>(), &rows_to_write).await?;
        // Python: `self.pool.post_init(mark_modified, self.browse(ids), cols[2:])`
        let fnames: Vec<&str> = cols[2..].iter().map(String::as_str).collect();
        post_init_mark_modified_stub(recs, ids.clone(), fnames).await?;
        for (row, id) in rows_to_write.iter().zip(ids.iter()) {
            let key = (row[0].to_string(), row[1].to_string());
            field_ids.push((key, Value::from(*id)));
        }
    }

    // update their XML id
    let module = recs.env().context().get("module").cloned().unwrap_or(Value::Null);
    if !module.is_truthy() {
        return Ok(Ret::None);
    }

    let mut data_list: Vec<Value> = Vec::new();
    let module_str = module.as_str().unwrap_or_default().to_string();
    for ((field_model, field_name), field_id) in &field_ids {
        if is_field_defined_by_module_impl(recs, field_model, field_name, &module_str).await? {
            let xml_id = format!(
                "{}.field_{}__{}",
                module_str,
                field_model.replace('.', "_"),
                field_name
            );
            data_list.push(v!({"xml_id": xml_id, "record": field_id.clone()}));
        }
    }
    recs.model("ir.model.data")
        .call("_update_xmlids", &[Value::from_vec(data_list)], &Object::new())
        .await?;
    Ok(Ret::None)
}

odoo_orm::method! {
    /// `_reflect_fields(model_names)` (ir_model.py:1367): reflect the fields of
    /// the given models.
    pub async fn _reflect_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        reflect_fields_impl(recs, &model_names).await
    }
}

// ---------------------------------------------------------------------------
// _is_field_defined_by_module (ir_model.py:1420-1436).
// ---------------------------------------------------------------------------

/// The body of `_is_field_defined_by_module()`: whether ``module`` defines the
/// field ``field_name`` of the model ``model_name`` in the registry.
pub(crate) async fn is_field_defined_by_module_impl(
    recs: &Records,
    model_name: &str,
    field_name: &str,
    module: &str,
) -> OdooResult<bool> {
    let registry = recs.env().registry();
    let Some(class) = registry.get(model_name) else {
        return Ok(false);
    };
    let Some(_field) = class.field(field_name) else {
        return Ok(false);
    };
    // Python reads `model._original_module`, `field._modules` and
    // `model._inherit_module`; the port keeps them on the composition
    let meta = registry.models_meta();
    let Some(composition) = meta.get(model_name) else {
        return Ok(false);
    };
    // `module == model._original_module`
    if composition.module.as_deref() == Some(module) {
        return Ok(true);
    }
    // `module in field._modules` -- the module defines a field of this name
    if composition
        .defs
        .iter()
        .any(|def| def.module() == module && def.fields().iter().any(|f| f.name == field_name))
    {
        return Ok(true);
    }
    // module introduced field on model by inheritance
    for (parent, parent_module) in &composition.inherit_module {
        if parent_module == module {
            let parent_has_field = registry
                .get(parent)
                .map(|class| class.field(field_name).is_some())
                .unwrap_or(false);
            if parent_has_field {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

odoo_orm::method! {
    /// `_is_field_defined_by_module(model_name, field_name, module)`
    /// (ir_model.py:1420): return whether ``module`` defines the field
    /// ``field_name`` of the model ``model_name`` in the registry, i.e. whether
    /// reflecting the field for ``module`` gives it an XML id.
    pub async fn _is_field_defined_by_module(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        let module: String = p.get("module", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(
            is_field_defined_by_module_impl(recs, &model_name, &field_name, &module).await?,
        )))
    }
}

// ---------------------------------------------------------------------------
// _reflect_field_groups (ir_model.py:1438-1491).
// ---------------------------------------------------------------------------

/// The `lookup_group` closure of `_reflect_field_groups`: the database id of
/// the group ``xmlid``.
async fn lookup_group(recs: &Records, field: &str, xmlid: &str) -> OdooResult<i64> {
    let ret = recs.model("ir.model.data").call("_xmlid_lookup", &[v!(xmlid)], &Object::new()).await;
    let (model, res_id) = match ret {
        Ok(ret) => {
            let value = ret_value(ret, "_xmlid_lookup")?;
            let items = value.as_slice().map(|items| items.to_vec()).unwrap_or_default();
            (
                items.first().cloned().unwrap_or(Value::Null),
                items.get(1).and_then(Value::to_i64),
            )
        }
        // Python catches the ValueError of _xmlid_lookup and raises with the
        // field name in the message
        Err(_) => {
            return Err(OdooError::internal(format!("{field} failed to lookup group xmlid {xmlid}")));
        }
    };
    // Python: `assert model == 'res.groups' and res_id, "In"` (truncated message)
    if !(model == v!("res.groups") && res_id.is_some()) {
        return Err(OdooError::internal("In"));
    }
    Ok(res_id.unwrap_or_default())
}

/// The body of `_reflect_field_groups()`: synchronize the groups field based on
/// the 'groups' attribute declared in the model field's definitions.
pub(crate) async fn reflect_field_groups_impl(recs: &Records, model_names: &[String]) -> OdooResult<()> {
    if model_names.is_empty() {
        return Ok(());
    }

    let mut model_ids: Vec<Value> = Vec::new();
    for model_name in model_names {
        let ret = recs
            .model("ir.model")
            .call("_get_id", &[Value::from(model_name.as_str())], &Object::new())
            .await?;
        model_ids.push(ret_value(ret, "_get_id")?);
    }
    let existing_fields = recs
        .sudo(true)
        .search(&v!([v!(["model_id", "in", Value::from_vec(model_ids)])]), 0, None, None)
        .await?;
    let mut existing: std::collections::BTreeSet<(i64, i64)> = std::collections::BTreeSet::new();
    for field in existing_fields.iter() {
        let field_id = field.get("id").await?.to_i64();
        let groups = field.recs("groups").await?;
        for group in groups.iter() {
            if let (Some(field_id), Some(group_id)) = (field_id, group.get("id").await?.to_i64()) {
                existing.insert((field_id, group_id));
            }
        }
    }

    let mut expected: std::collections::BTreeSet<(i64, i64)> = std::collections::BTreeSet::new();
    for model_name in model_names {
        let field_ids = get_ids_impl(recs, &Value::from(model_name.as_str())).await?;
        let class = recs.env().registry().get_model(model_name)?;
        for field in class.fields.values() {
            let (field_id, xmlids): (i64, Vec<&str>) = match &field.groups {
                Some(GroupsSpec::XmlIds(xmlids)) if !xmlids.is_empty() && xmlids != "." => {
                    // Python: `field_ids[field.name]` raises KeyError when missing
                    let field_id = match field_ids.get(&field.name).and_then(Value::to_i64) {
                        Some(id) => id,
                        None => {
                            return Err(OdooError::internal(format!(
                                "no field {}.{} in ir.model.fields",
                                model_name, field.name
                            )));
                        }
                    };
                    (
                        field_id,
                        // ignore negative group specifications
                        xmlids.split(',').filter(|xmlid| !xmlid.starts_with('!')).collect(),
                    )
                }
                // Python also skips `fields.NO_ACCESS` ('.')
                _ => continue,
            };
            for xmlid in xmlids {
                let group_id =
                    lookup_group(recs, &field.display_name(), xmlid).await?;
                expected.insert((field_id, group_id));
            }
        }
    }

    recs.invalidate_model(Some(&["groups"]), true).await?;
    let to_add: Vec<(i64, i64)> = expected.difference(&existing).cloned().collect();
    if !to_add.is_empty() {
        // Python: `[list(array) for array in zip(*to_add)]`
        let (field_ids, group_ids): (Vec<Value>, Vec<Value>) = to_add
            .iter()
            .map(|(f, g)| (Value::from(*f), Value::from(*g)))
            .unzip();
        recs.env()
            .cr()
            .execute(
                "INSERT INTO ir_model_fields_group_rel(field_id, group_id)
                 SELECT * FROM UNNEST(%s, %s)",
                &[Value::Array(field_ids), Value::Array(group_ids)],
            )
            .await?;
    }
    let to_remove: Vec<(i64, i64)> = existing.difference(&expected).cloned().collect();
    if !to_remove.is_empty() {
        let (field_ids, group_ids): (Vec<Value>, Vec<Value>) = to_remove
            .iter()
            .map(|(f, g)| (Value::from(*f), Value::from(*g)))
            .unzip();
        recs.env()
            .cr()
            .execute(
                "DELETE FROM ir_model_fields_group_rel rel
                 WHERE EXISTS (
                     SELECT FROM UNNEST(%s, %s) AS rm(field_id, group_id)
                     WHERE rm.field_id = rel.field_id AND rm.group_id = rel.group_id
                 )",
                &[Value::Array(field_ids), Value::Array(group_ids)],
            )
            .await?;
    }
    Ok(())
}

odoo_orm::method! {
    /// `_reflect_field_groups(model_names)` (ir_model.py:1438): synchronize the
    /// groups field based on the 'groups' attribute declared in the model
    /// field's definitions.
    pub async fn _reflect_field_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        reflect_field_groups_impl(recs, &model_names).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Manual field data (ir_model.py:1494-1583).
// ---------------------------------------------------------------------------

/// The body of `_all_manual_field_data()`: the manual fields of every model,
/// as `{model: {name: row}}` (ormcache'd under 'stable').
pub(crate) async fn all_manual_field_data_impl(recs: &Records) -> OdooResult<Object> {
    let cr = recs.env().cr();
    // we cannot use self._fields to determine translated fields, as it has not been set up yet
    cr.execute(
        "SELECT *, field_description->>'en_US' AS field_description, help->>'en_US' AS help
         FROM ir_model_fields
         WHERE state = 'manual'",
        &[],
    )
    .await?;
    let mut result = Object::new();
    for row in cr.dictfetchall().await? {
        let model = row.get("model").cloned().unwrap_or(Value::Null).to_string();
        let name = row.get("name").cloned().unwrap_or(Value::Null).to_string();
        let entry = result.entry(model).or_insert_with(|| Value::object());
        if let Value::Object(fields) = entry {
            fields.insert(name, Value::Object(row));
        }
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_all_manual_field_data()` (ir_model.py:1494) -- `@api.ormcache(cache='stable')`.
    pub async fn _all_manual_field_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(all_manual_field_data_impl(recs).await?.into()))
    }
}

/// The body of `_get_manual_field_data()`: the given model's manual field data.
pub(crate) async fn get_manual_field_data_impl(recs: &Records, model_name: &str) -> OdooResult<Object> {
    let all = all_manual_field_data_impl(recs).await?;
    Ok(all.get(model_name).and_then(Value::as_object).cloned().unwrap_or_default())
}

odoo_orm::method! {
    /// `_get_manual_field_data(model_name)` (ir_model.py:1507): return the
    /// given model's manual field data.
    pub async fn _get_manual_field_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        Ok(Ret::Value(get_manual_field_data_impl(recs, &model_name).await?.into()))
    }
}

/// The body of `_instanciate_attrs()`: the parameters for a field instance for
/// ``field_data``; `None` when the field cannot be instanciated yet.
///
/// Python returns a dict whose `'compute'` holds a *function* (built by
/// `make_compute`); a function cannot travel in a `Value`, so the port returns
/// the attrs dict and the compute spec side by side.
pub(crate) async fn instanciate_attrs_impl(
    recs: &Records,
    field_data: &Object,
) -> OdooResult<Option<(Object, Option<MethodSpec>)>> {
    let copied = field_data.get("copied").is_some_and(Value::is_truthy);
    let mut attrs = Object::new();
    attrs.insert("manual".to_string(), Value::from(true));
    attrs.insert("string".to_string(), field_data.get("field_description").cloned().unwrap_or(Value::Null));
    attrs.insert("help".to_string(), field_data.get("help").cloned().unwrap_or(Value::Null));
    attrs.insert("index".to_string(), field_data.get("index").cloned().unwrap_or(Value::Null));
    attrs.insert("copy".to_string(), Value::from(copied));
    attrs.insert("related".to_string(), field_data.get("related").cloned().unwrap_or(Value::Null));
    attrs.insert("required".to_string(), Value::from(field_data.get("required").is_some_and(Value::is_truthy)));
    attrs.insert("readonly".to_string(), Value::from(field_data.get("readonly").is_some_and(Value::is_truthy)));
    attrs.insert("store".to_string(), Value::from(field_data.get("store").is_some_and(Value::is_truthy)));
    attrs.insert(
        "company_dependent".to_string(),
        Value::from(field_data.get("company_dependent").is_some_and(Value::is_truthy)),
    );
    let ttype = field_data.get("ttype").and_then(Value::as_str).unwrap_or_default();
    let related = field_data.get("related").cloned().unwrap_or(Value::Null);
    if ttype == "char" || ttype == "text" || ttype == "html" {
        // Python: `FIELD_TRANSLATE.get(field_data['translate'], True)`
        let translate = match field_data.get("translate").and_then(Value::as_str) {
            None => Value::from(false),     // the None key maps to False
            Some("standard") => Value::from(true),
            Some(_) => Value::from(true),   // html/xml translate: unknown keys default to True
        };
        attrs.insert("translate".to_string(), translate);
        if ttype == "char" {
            let size = field_data.get("size").cloned().unwrap_or(Value::Null);
            attrs.insert("size".to_string(), if size.is_truthy() { size } else { Value::Null });
            if copied {
                attrs.shift_remove("copy"); // use the default setting for "(copy)"
            }
        } else if ttype == "html" {
            for key in [
                "sanitize",
                "sanitize_overridable",
                "sanitize_tags",
                "sanitize_attributes",
                "sanitize_style",
                "sanitize_form",
                "strip_style",
                "strip_classes",
            ] {
                attrs.insert(key.to_string(), field_data.get(key).cloned().unwrap_or(Value::Null));
            }
        }
    } else if ttype == "selection" || ttype == "reference" {
        if !related.is_truthy() {
            let field_id = field_data.get("id").cloned().unwrap_or(Value::Null);
            let ret = recs
                .model("ir.model.fields.selection")
                .call("_get_selection_data", &[field_id], &Object::new())
                .await?;
            attrs.insert("selection".to_string(), ret_value(ret, "_get_selection_data")?);
        }
        if ttype == "selection" {
            attrs.insert(
                "group_expand".to_string(),
                field_data.get("group_expand").cloned().unwrap_or(Value::Null),
            );
        }
    } else if ttype == "many2one" {
        let relation = field_data.get("relation").cloned().unwrap_or(Value::Null);
        if !recs.env().registry().loaded && !recs.env().contains_model(&relation.to_string()) {
            return Ok(None);
        }
        attrs.insert("comodel_name".to_string(), relation);
        attrs.insert("on_delete".to_string(), field_data.get("on_delete").cloned().unwrap_or(Value::Null));
        let domain = field_data.get("domain").cloned().unwrap_or(Value::Null);
        let domain_text = if domain.is_truthy() { domain.to_string() } else { "[]".to_string() };
        attrs.insert("domain".to_string(), expr_eval(&domain_text, None)?);
        let group_expand = field_data.get("group_expand").is_some_and(Value::is_truthy);
        attrs.insert(
            "group_expand".to_string(),
            if group_expand { v!("_read_group_expand_full") } else { Value::Null },
        );
    } else if ttype == "one2many" {
        let relation = field_data.get("relation").cloned().unwrap_or(Value::Null);
        let relation_field = field_data.get("relation_field").cloned().unwrap_or(Value::Null);
        let in_registry = recs.env().registry().get(&relation.to_string())
            .map(|class| class.field(&relation_field.to_string()).is_some())
            .unwrap_or(false);
        let in_manual_data = get_manual_field_data_impl(recs, &relation.to_string())
            .await?
            .contains_key(&relation_field.to_string());
        if !recs.env().registry().loaded && !(in_registry || in_manual_data) {
            return Ok(None);
        }
        attrs.insert("comodel_name".to_string(), relation);
        attrs.insert("inverse_name".to_string(), relation_field);
        let domain = field_data.get("domain").cloned().unwrap_or(Value::Null);
        let domain_text = if domain.is_truthy() { domain.to_string() } else { "[]".to_string() };
        attrs.insert("domain".to_string(), expr_eval(&domain_text, None)?);
    } else if ttype == "many2many" {
        let relation = field_data.get("relation").cloned().unwrap_or(Value::Null);
        if !recs.env().registry().loaded && !recs.env().contains_model(&relation.to_string()) {
            return Ok(None);
        }
        let model_name = field_data.get("model").and_then(Value::as_str).unwrap_or_default();
        let comodel_name = relation.as_str().unwrap_or_default();
        let (rel, col1, col2) = super::checks::custom_many2many_names_impl(recs, model_name, comodel_name).await?;
        let relation_table = field_data.get("relation_table").cloned().unwrap_or(Value::Null);
        attrs.insert(
            "relation".to_string(),
            if relation_table.is_truthy() { relation_table } else { Value::from(rel) },
        );
        let column1_value = field_data.get("column1").cloned().unwrap_or(Value::Null);
        attrs.insert(
            "column1".to_string(),
            if column1_value.is_truthy() { column1_value } else { Value::from(col1) },
        );
        let column2_value = field_data.get("column2").cloned().unwrap_or(Value::Null);
        attrs.insert(
            "column2".to_string(),
            if column2_value.is_truthy() { column2_value } else { Value::from(col2) },
        );
        let domain = field_data.get("domain").cloned().unwrap_or(Value::Null);
        let domain_text = if domain.is_truthy() { domain.to_string() } else { "[]".to_string() };
        attrs.insert("domain".to_string(), expr_eval(&domain_text, None)?);
    } else if ttype == "monetary" {
        // be sure that custom monetary field are always instanciated
        let currency_field = field_data.get("currency_field").cloned().unwrap_or(Value::Null);
        if !recs.env().registry().loaded
            && currency_field.is_truthy()
            && !is_manual_name_impl(&currency_field.to_string())
        {
            return Ok(None);
        }
        attrs.insert("currency_field".to_string(), currency_field);
    }
    // add compute function if given
    let compute = field_data.get("compute").cloned().unwrap_or(Value::Null);
    if compute.is_truthy() {
        // Python: `attrs['compute'] = make_compute(field_data['compute'], field_data['depends'])`
        let depends = field_data.get("depends").cloned().unwrap_or(Value::Null);
        let compute_spec = make_compute_stub(recs, &compute, &depends).await?;
        return Ok(Some((attrs, Some(compute_spec))));
    }
    Ok(Some((attrs, None)))
}

odoo_orm::method! {
    /// `_instanciate_attrs(field_data)` (ir_model.py:1511): return the
    /// parameters for a field instance for ``field_data``.
    pub async fn _instanciate_attrs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_data: Object = p.get("field_data", Object::new())?;
        p.done()?;
        match instanciate_attrs_impl(recs, &field_data).await? {
            Some((attrs, _compute)) => Ok(Ret::Value(attrs.into())),
            None => Ok(Ret::Value(Value::Null)),
        }
    }
}

/// The body of `_is_manual_name()`.
pub(crate) fn is_manual_name_impl(name: &str) -> bool {
    name.starts_with("x_")
}

odoo_orm::method! {
    /// `_is_manual_name(name)` (ir_model.py:1586).
    pub async fn _is_manual_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(is_manual_name_impl(&name))))
    }
}

// ---------------------------------------------------------------------------
// Field translations (ir_model.py:1590-1648).
// ---------------------------------------------------------------------------

/// The body of `_get_fields_cached()`: the translated information of all model
/// field's in the context's language, as `{field_name: {id, help,
/// field_description, [selection]}}` (Python returns a `frozendict`; the
/// port's `Object` is already treated as immutable).
pub(crate) async fn get_fields_cached_impl(recs: &Records, model_name: &Value) -> OdooResult<Object> {
    let mapping = get_ids_impl(recs, model_name).await?;
    let ids: Vec<Id> = mapping.values().filter_map(|id| id.to_i64()).map(Id::Db).collect();
    let fields = recs.sudo(true).browse(ids);
    let mut result = Object::new();
    for field in fields.iter() {
        let name = field.get("name").await?.to_string();
        result.insert(
            name,
            v!({
                "id": field.get("id").await?,
                "help": field.get("help").await?,
                "field_description": field.get("field_description").await?,
            }),
        );
    }
    for field in fields.iter() {
        let ttype = field.get("ttype").await?;
        if ttype == v!("selection") || ttype == v!("reference") {
            let name = field.get("name").await?.to_string();
            let selection_ids = field.recs("selection_ids").await?;
            let mut pairs = Vec::with_capacity(selection_ids.len());
            for sel in selection_ids.iter() {
                pairs.push(Value::Tuple(vec![
                    sel.get("value").await?,
                    sel.get("name").await?,
                ]));
            }
            if let Some(entry) = result.get_mut(&name) {
                entry.insert("selection".to_string(), Value::from_vec(pairs));
            }
        }
    }
    Ok(result)
}

/// `self._get_fields_cached(model_name)` as the Python callers read it: the
/// dynamic dispatch keeps the ormcache'd method reachable (its key carries
/// `env.lang`, resolved by the ORM evaluator) and overrides overridable.
async fn fields_cached_value(recs: &Records, model_name: &Value) -> OdooResult<Object> {
    let cached = recs.call("_get_fields_cached", &[model_name.clone()], &Object::new()).await?;
    match cached {
        Ret::Value(cached) => Ok(Object::from_value(&cached)?),
        _ => Err(OdooError::internal("_get_fields_cached() did not return a value")),
    }
}

odoo_orm::method! {
    /// `_get_fields_cached(model_name)` (ir_model.py:1628): return the
    /// translated information of all model field's in the context's language.
    /// Note that the result contains the available translations only.
    /// (ormcache'd under 'stable' with the keys `model_name` and `env.lang`.)
    pub async fn _get_fields_cached(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(get_fields_cached_impl(recs, &model_name).await?.into()))
    }
}

odoo_orm::method! {
    /// `get_field_string(model_name)` (ir_model.py:1590): return the
    /// translation of fields strings in the context's language. Note that the
    /// result contains the available translations only.
    ///
    /// :param model_name: the name of a model
    /// :return: the model's fields' strings as a dictionary `{field_name: field_string}`
    pub async fn get_field_string(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Null)?;
        p.done()?;
        // cached = self._get_fields_cached(model_name) -- through the ormcache
        let cached = fields_cached_value(recs, &model_name).await?;
        let mut result = Object::new();
        for (name, values) in &cached {
            result.insert(name.clone(), values.get("field_description").cloned().unwrap_or(Value::Null));
        }
        Ok(Ret::Value(result.into()))
    }
}

odoo_orm::method! {
    /// `get_field_help(model_name)` (ir_model.py:1603): return the translation
    /// of fields help in the context's language. Note that the result contains
    /// the available translations only.
    ///
    /// :param model_name: the name of a model
    /// :return: the model's fields' help as a dictionary `{field_name: field_help}`
    pub async fn get_field_help(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Null)?;
        p.done()?;
        // cached = self._get_fields_cached(model_name) -- through the ormcache
        let cached = fields_cached_value(recs, &model_name).await?;
        let mut result = Object::new();
        for (name, values) in &cached {
            result.insert(name.clone(), values.get("help").cloned().unwrap_or(Value::Null));
        }
        Ok(Ret::Value(result.into()))
    }
}

odoo_orm::method! {
    /// `get_field_selection(model_name, field_name)` (ir_model.py:1616): return
    /// the translation of a field's selection in the context's language. Note
    /// that the result contains the available translations only.
    ///
    /// :param model_name: the name of the field's model
    /// :param field_name: the name of the field
    /// :return: the fields' selection as a list
    pub async fn get_field_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Null)?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        // cached = self._get_fields_cached(model_name) -- through the ormcache
        let cached = fields_cached_value(recs, &model_name).await?;
        let selection = cached
            .get(&field_name)
            .and_then(|entry| entry.get("selection").cloned())
            .unwrap_or_else(|| Value::array());
        Ok(selection.into())
    }
}

// ---------------------------------------------------------------------------
// Stubs -- the single `todo!()` lines the integrator replaces (the call flow
// around them is complete).
// ---------------------------------------------------------------------------

/// Python `select_en(self, ['id'] + cols, model_names)` (ir_model.py:1394) --
/// module-level helper of unit base-ir-model: select the given columns with
/// the translated fields read in 'en_US'.
async fn select_en_stub(
    recs: &Records,
    fnames: &[&str],
    model_names: &[String],
) -> OdooResult<Vec<Vec<Value>>> {
    let _ = (recs, fnames, model_names);
    todo!("TODO(port): ir_model.py:1394 uses the module-level select_en (unit base-ir-model)")
}

/// Python `upsert_en(self, cols, rows, conflict)` (ir_model.py:1401) --
/// module-level helper of unit base-ir-model.
async fn upsert_en_stub(recs: &Records, cols: &[&str], rows: &[Vec<Value>]) -> OdooResult<Vec<i64>> {
    let _ = (recs, cols, rows);
    todo!("TODO(port): ir_model.py:1401 uses the module-level upsert_en (unit base-ir-model)")
}

/// Python `self.pool.post_init(mark_modified, self.browse(ids), fnames)`
/// (ir_model.py:1404) -- `mark_modified` is a module-level helper of unit
/// base-ir-model.
async fn post_init_mark_modified_stub(recs: &Records, ids: Vec<i64>, fnames: Vec<&str>) -> OdooResult<()> {
    let _ = (recs, ids, fnames);
    todo!("TODO(port): ir_model.py:1404 uses pool.post_init(mark_modified) (unit base-ir-model)")
}

/// Python `make_compute(text, deps)` (ir_model.py:1582) -- module-level helper
/// of unit base-ir-model: a compute function built from the stored code body.
async fn make_compute_stub(recs: &Records, text: &Value, deps: &Value) -> OdooResult<MethodSpec> {
    let _ = (recs, text, deps);
    todo!("TODO(port): ir_model.py:1582 uses the module-level make_compute (unit base-ir-model)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// The unit crate carries no async runtime; the futures under test never
    /// yield (they touch no I/O), so poll them to completion directly.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        let mut fut = std::pin::pin!(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(output) => return output,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// A registry with the models the reflection helpers look up, and the
    /// `ir.model.fields` class itself (no database involved).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("base_ir_model_fields_reflect_test", Vec::new());
        let class = Arc::new(ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields")));
        registry.set_model("ir.model.fields", Arc::clone(&class));
        registry.set_model("res.partner", Arc::new(ModelClass::new("res.partner", ModelMeta::new("res.partner"))));
        registry.set_model("res.users", Arc::new(ModelClass::new("res.users", ModelMeta::new("res.users"))));
        (Environment::detached(Arc::new(registry)), class)
    }

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    #[test]
    fn test_translate_to_column() {
        // Python: `next(k for k, v in FIELD_TRANSLATE.items() if v == field.translate)`
        let translated = defined("res.partner", FieldDef::char("name").translate(true));
        assert_eq!(translate_to_column(&translated), v!("standard"));
        let plain = defined("res.partner", FieldDef::char("ref"));
        assert_eq!(translate_to_column(&plain), Value::Null);
        let untranslated = defined("res.partner", FieldDef::char("ref").translate(false));
        assert_eq!(translate_to_column(&untranslated), Value::Null);
    }

    #[test]
    fn test_reflect_field_params_many2one() {
        let field = defined(
            "res.partner",
            FieldDef::many2one("partner_id", "res.users").string("Partner").required(true).ondelete("restrict"),
        );
        let row = reflect_field_params_impl(&field, 7).unwrap();
        assert_eq!(row.get("model_id"), Some(&v!(7)));
        assert_eq!(row.get("model"), Some(&v!("res.partner")));
        assert_eq!(row.get("name"), Some(&v!("partner_id")));
        assert_eq!(row.get("field_description"), Some(&v!("Partner")));
        assert_eq!(row.get("ttype"), Some(&v!("many2one")));
        assert_eq!(row.get("relation"), Some(&v!("res.users")));
        assert_eq!(row.get("on_delete"), Some(&v!("restrict")));
        assert_eq!(row.get("state"), Some(&v!("base")));
        assert_eq!(row.get("required"), Some(&v!(true)));
        // `field.sanitize` is None for non-html fields
        assert_eq!(row.get("sanitize"), Some(&Value::Null));
    }

    #[test]
    fn test_reflect_field_params_manual_char() {
        let field = defined(
            "res.partner",
            FieldDef::char("x_note").manual().translate(true).store(false).copy(false),
        );
        let row = reflect_field_params_impl(&field, 1).unwrap();
        assert_eq!(row.get("state"), Some(&v!("manual")));
        assert_eq!(row.get("ttype"), Some(&v!("char")));
        assert_eq!(row.get("translate"), Some(&v!("standard")));
        assert_eq!(row.get("store"), Some(&v!(false)));
        assert_eq!(row.get("copied"), Some(&v!(false)));
        // the size column only exists on Char fields
        assert_eq!(row.get("size"), Some(&Value::Null));
    }

    #[test]
    fn test_instanciate_attrs_char() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let mut field_data = Object::new();
        field_data.insert("ttype".to_string(), v!("char"));
        field_data.insert("field_description".to_string(), v!("Note"));
        field_data.insert("help".to_string(), v!("A note"));
        field_data.insert("index".to_string(), v!("btree"));
        field_data.insert("copied".to_string(), v!(true));
        field_data.insert("related".to_string(), Value::Null);
        field_data.insert("required".to_string(), v!(false));
        field_data.insert("readonly".to_string(), v!(false));
        field_data.insert("store".to_string(), v!(true));
        field_data.insert("company_dependent".to_string(), v!(false));
        field_data.insert("translate".to_string(), v!("standard"));
        field_data.insert("size".to_string(), v!(64));
        let (attrs, compute) = block_on(instanciate_attrs_impl(&recs, &field_data)).unwrap().unwrap();
        assert!(compute.is_none());
        assert_eq!(attrs.get("string"), Some(&v!("Note")));
        assert_eq!(attrs.get("help"), Some(&v!("A note")));
        assert_eq!(attrs.get("index"), Some(&v!("btree")));
        // `FIELD_TRANSLATE['standard']` is True
        assert_eq!(attrs.get("translate"), Some(&v!(true)));
        assert_eq!(attrs.get("size"), Some(&v!(64)));
        // Python pops 'copy' to use the default setting for "(copy)"
        assert!(!attrs.contains_key("copy"));
    }

    #[test]
    fn test_instanciate_attrs_many2one() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, ());
        let mut field_data = Object::new();
        field_data.insert("ttype".to_string(), v!("many2one"));
        field_data.insert("field_description".to_string(), v!("User"));
        field_data.insert("relation".to_string(), v!("res.users"));
        field_data.insert("on_delete".to_string(), v!("cascade"));
        field_data.insert("domain".to_string(), v!("[]"));
        field_data.insert("group_expand".to_string(), v!(false));
        let (attrs, compute) = block_on(instanciate_attrs_impl(&recs, &field_data)).unwrap().unwrap();
        assert!(compute.is_none());
        assert_eq!(attrs.get("comodel_name"), Some(&v!("res.users")));
        assert_eq!(attrs.get("on_delete"), Some(&v!("cascade")));
        // Python: `expr_eval(field_data['domain'] or '[]')`
        assert_eq!(attrs.get("domain"), Some(&v!([])));
        assert_eq!(attrs.get("group_expand"), Some(&Value::Null));
    }

    #[test]
    fn test_is_manual_name() {
        assert!(is_manual_name_impl("x_color"));
        assert!(!is_manual_name_impl("color"));
        assert!(!is_manual_name_impl("x")); // Python startswith('x_')
    }
}
