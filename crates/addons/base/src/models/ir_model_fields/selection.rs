//! Port of `odoo/addons/base/models/ir_model.py` lines 1736-2084:
//! `IrModelFieldsSelection` (unit base-ir-model-fields).

use std::collections::HashMap;

use odoo::prelude::*;

use odoo_orm::fields::{FieldArgs, FieldType, MethodSpec, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::sql::{CursorSqlExt, SQL, SqlArg};

use super::ret_value;

// ---------------------------------------------------------------------------
// Selection lookups (ir_model.py:1754-1767).
// ---------------------------------------------------------------------------

/// The body of `_get_selection_data()`: the field's selection as the registry
/// expects it (no translations).
pub(crate) async fn get_selection_data_impl(recs: &Records, field_id: &Value) -> OdooResult<Value> {
    let cr = recs.env().cr();
    cr.execute(
        "SELECT value, name->>'en_US'
         FROM ir_model_fields_selection
         WHERE field_id=%s
         ORDER BY sequence, id",
        &[field_id.clone()],
    )
    .await?;
    let rows = cr.fetchall().await?;
    let tuples: Vec<Value> = rows.into_iter().map(Value::Tuple).collect();
    Ok(Value::from_vec(tuples))
}

odoo_orm::method! {
    /// `_get_selection_data(field_id)` (ir_model.py:1759).
    pub async fn _get_selection_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_id: Value = p.get("field_id", Value::Null)?;
        p.done()?;
        Ok(get_selection_data_impl(recs, &field_id).await?.into())
    }
}

odoo_orm::method! {
    /// `_get_selection(field_id)` (ir_model.py:1754): return the given field's
    /// selection as a list of pairs (value, string).
    pub async fn _get_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_id: Value = p.get("field_id", Value::Null)?;
        p.done()?;
        recs.flush_model(Some(&["value", "name", "field_id", "sequence"])).await?;
        Ok(get_selection_data_impl(recs, &field_id).await?.into())
    }
}

// ---------------------------------------------------------------------------
// Reflection (ir_model.py:1769-1834).
// ---------------------------------------------------------------------------

/// The body of `_reflect_selections()`: reflect the selections of the fields of
/// the given models.
pub(crate) async fn reflect_selections_impl(recs: &Records, model_names: &[String]) -> OdooResult<Ret> {
    let registry = recs.env().registry();
    // Python: the fields of type selection/reference whose selection is a
    // static tuple (the port's `SelectionSpec::Static`)
    let mut fields: Vec<odoo_orm::fields::FieldDef> = Vec::new();
    for model_name in model_names {
        let class = registry.get_model(model_name)?;
        for field in class.fields.values() {
            let static_selection = match &field.args {
                FieldArgs::Selection { selection: Some(spec), .. } => matches!(spec, SelectionSpec::Static(_)),
                _ => false,
            };
            if static_selection && (field.ty == FieldType::Selection || field.ty == FieldType::Reference) {
                fields.push(field.clone());
            }
        }
    }
    if fields.is_empty() {
        return Ok(Ret::None);
    }
    // Python raises ValidationError when a static selection carries a non-str
    // value/label; the port's `SelectionSpec::Static` cannot hold one (dropped)

    // determine expected and existing rows
    let mut expected: Vec<((Value, Value), (Value, i64))> = Vec::new(); // {(field_id, value): (label, index)}
    for field in &fields {
        let mapping = super::crud::get_ids_impl(recs, &Value::from(field.model_name.as_str())).await?;
        // Python: `IMF._get_ids(field.model_name)[field.name]` raises KeyError
        let field_id = mapping.get(&field.name).cloned().ok_or_else(|| {
            OdooError::internal(format!("no field {}.{} in ir.model.fields", field.model_name, field.name))
        })?;
        let pairs = match &field.args {
            FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } => pairs.clone(),
            _ => Vec::new(),
        };
        for (index, (value, label)) in pairs.iter().enumerate() {
            expected.push((
                (field_id.clone(), Value::from(value.as_str())),
                (Value::from(label.as_str()), index as i64),
            ));
        }
    }

    let cr = recs.env().cr();
    let models = Value::Tuple(model_names.iter().map(|m| Value::from(m.as_str())).collect());
    let query = "SELECT s.field_id, s.value, s.name->>'en_US', s.sequence
                 FROM ir_model_fields_selection s, ir_model_fields f
                 WHERE s.field_id = f.id AND f.model IN %s";
    cr.execute(query, &[models.clone()]).await?;
    // Python: `existing = {row[:2]: row[2:] for row in cr.fetchall()}` -- key is
    // `(field_id, value)`, value is `(name, sequence)`
    let mut existing: HashMap<(String, String), (Value, Value)> = HashMap::new();
    for row in cr.fetchall().await? {
        let key = (
            row.first().and_then(Value::to_i64).unwrap_or_default().to_string(),
            row.get(1).map(Value::to_string).unwrap_or_default(),
        );
        existing.insert(
            key,
            (row.get(2).cloned().unwrap_or(Value::Null), row.get(3).cloned().unwrap_or(Value::Null)),
        );
    }

    // create or update rows
    let cols = ["field_id", "value", "name", "sequence"];
    let mut rows: Vec<Vec<Value>> = Vec::new();
    for ((field_id, value), (label, index)) in &expected {
        let key = (field_id.to_i64().unwrap_or_default().to_string(), value.to_string());
        let matches_existing = existing
            .get(&key)
            .map(|(name, sequence)| name.py_eq(label) && sequence.py_eq(&Value::from(*index)))
            .unwrap_or(false);
        if !matches_existing {
            rows.push(vec![field_id.clone(), value.clone(), label.clone(), Value::from(*index)]);
        }
    }
    if !rows.is_empty() {
        // Python: `ids = upsert_en(self, cols, rows, ['field_id', 'value'])`
        let ids = upsert_en_stub(recs, &cols, &rows).await?;
        // Python: `self.pool.post_init(mark_modified, self.browse(ids), cols[2:])`
        post_init_mark_modified_stub(recs, ids.clone(), cols[2..].to_vec()).await?;
    }

    // update their XML ids
    let module = recs.env().context().get("module").cloned().unwrap_or(Value::Null);
    if !module.is_truthy() {
        return Ok(Ret::None);
    }

    let query = "SELECT f.model, f.name, s.value, s.id
                 FROM ir_model_fields_selection s, ir_model_fields f
                 WHERE s.field_id = f.id AND f.model IN %s";
    cr.execute(query, &[models]).await?;
    // Python: `selection_ids = {row[:3]: row[3] for row in cr.fetchall()}`
    let mut selection_ids: HashMap<(String, String, String), Value> = HashMap::new();
    for row in cr.fetchall().await? {
        let key = (
            row.first().map(Value::to_string).unwrap_or_default(),
            row.get(1).map(Value::to_string).unwrap_or_default(),
            row.get(2).map(Value::to_string).unwrap_or_default(),
        );
        selection_ids.insert(key, row.get(3).cloned().unwrap_or(Value::Null));
    }

    let mut data_list: Vec<Value> = Vec::new();
    for field in &fields {
        let model = recs.env().model(&field.model_name);
        let _ = &model;
        // Python: `for value, modules in field._selection_modules(model).items()`
        for (value, modules) in selection_modules_stub(recs, field).await? {
            for m in modules {
                let module_name = m.to_string();
                let value_str = value.to_string();
                // Python: `xml_id = selection_xmlid(m, field.model_name, field.name, value)`
                let xml_id = selection_xmlid_stub(&module_name, &field.model_name, &field.name, &value_str);
                let key = (field.model_name.clone(), field.name.clone(), value_str);
                // Python: `selection_ids[field.model_name, field.name, value]` raises KeyError
                let Some(selection_id) = selection_ids.get(&key) else {
                    return Err(OdooError::internal(format!("no selection id for {key:?}")));
                };
                data_list.push(v!({"xml_id": xml_id, "record": selection_id.clone()}));
            }
        }
    }
    recs.model("ir.model.data")
        .call("_update_xmlids", &[Value::from_vec(data_list)], &Object::new())
        .await?;
    Ok(Ret::None)
}

odoo_orm::method! {
    /// `_reflect_selections(model_names)` (ir_model.py:1769): reflect the
    /// selections of the fields of the given models.
    pub async fn _reflect_selections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        reflect_selections_impl(recs, &model_names).await
    }
}

// ---------------------------------------------------------------------------
// _update_selection (ir_model.py:1836-1879).
// ---------------------------------------------------------------------------

/// The body of `_update_selection()`: set the selection of a field to the
/// given list, and return the row values of the given selection records.
pub(crate) async fn update_selection_impl(
    recs: &Records,
    model_name: &str,
    field_name: &str,
    selection: &Value,
) -> OdooResult<Value> {
    // Python: `self.env['ir.model.fields']._get_ids(model_name)[field_name]`
    let mapping = super::crud::get_ids_impl(recs, &Value::from(model_name)).await?;
    let field_id = mapping.get(field_name).cloned().ok_or_else(|| {
        OdooError::internal(format!("no field {model_name}.{field_name} in ir.model.fields"))
    })?;

    // selection rows {value: row}
    let mut cur_rows = existing_selection_data_impl(recs, model_name, field_name).await?;
    let mut new_rows: Vec<(String, Object)> = Vec::new();
    if let Some(pairs) = selection.as_slice() {
        for (index, pair) in pairs.iter().enumerate() {
            let items = pair.as_slice().map(|items| items.to_vec()).unwrap_or_default();
            let value = items.first().map(Value::to_string).unwrap_or_default();
            let label = items.get(1).cloned().unwrap_or(Value::Null);
            let mut row = Object::new();
            row.insert("value".to_string(), Value::from(value.as_str()));
            row.insert("name".to_string(), label);
            row.insert("sequence".to_string(), Value::from(index as i64));
            new_rows.push((value, row));
        }
    }

    let mut rows_to_insert: Vec<Object> = Vec::new();
    let mut rows_to_update: Vec<Object> = Vec::new();
    let mut rows_to_remove: Vec<i64> = Vec::new();
    // Python iterates `new_rows.keys() | cur_rows.keys()` (an unordered set
    // union); the port iterates the new keys first, then the current ones
    for (value, new_row) in &new_rows {
        let cur_row = cur_rows.get(value).and_then(Value::as_object);
        match cur_row {
            None => {
                let mut row = new_row.clone();
                row.insert(
                    "name".to_string(),
                    v!({"en_US": new_row.get("name").cloned().unwrap_or(Value::Null)}),
                );
                row.insert("field_id".to_string(), field_id.clone());
                rows_to_insert.push(row);
            }
            Some(cur_row) => {
                if new_row
                    .iter()
                    .any(|(key, new_value)| !new_value.py_eq(cur_row.get(key).unwrap_or(&Value::Null)))
                {
                    let mut row = new_row.clone();
                    row.insert(
                        "name".to_string(),
                        v!({"en_US": new_row.get("name").cloned().unwrap_or(Value::Null)}),
                    );
                    row.insert("id".to_string(), cur_row.get("id").cloned().unwrap_or(Value::Null));
                    rows_to_update.push(row);
                }
            }
        }
    }
    for (value, cur_row_value) in &cur_rows {
        if new_rows.iter().any(|(new_value, _)| new_value == value) {
            continue;
        }
        let cur_row = cur_row_value.as_object().cloned().unwrap_or_default();
        if recs.env().registry().ready {
            // removing a selection in the new list, at your own risks
            log::warn!(
                target: "odoo.addons.base.models.ir_model",
                "Removing selection value {} on {}.{}",
                cur_row.get("value").map(Value::to_string).unwrap_or_default(),
                model_name,
                field_name,
            );
        }
        if let Some(id) = cur_row.get("id").and_then(Value::to_i64) {
            rows_to_remove.push(id);
        }
    }

    if !rows_to_insert.is_empty() {
        let table = recs.class().table();
        // Python: `row_ids = query_insert(self.env.cr, self._table, rows_to_insert)`
        let row_ids = query_insert_stub(recs, &table, &rows_to_insert).await?;
        // update cur_rows for output
        for (row, row_id) in rows_to_insert.iter().zip(row_ids.iter()) {
            let mut out = row.clone();
            out.insert("id".to_string(), Value::from(*row_id));
            let value = row.get("value").and_then(Value::as_str).unwrap_or_default().to_string();
            cur_rows.insert(value, Value::Object(out));
        }
    }

    for row in &rows_to_update {
        let table = recs.class().table();
        // Python: `query_update(self.env.cr, self._table, row, ['id'])`
        query_update_stub(recs, &table, row).await?;
    }

    if !rows_to_remove.is_empty() {
        recs.browse(rows_to_remove).unlink().await?;
    }

    Ok(Value::Object(cur_rows))
}

odoo_orm::method! {
    /// `_update_selection(model_name, field_name, selection)` (ir_model.py:1836).
    pub async fn _update_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        let selection: Value = p.get("selection", Value::Null)?;
        p.done()?;
        Ok(update_selection_impl(recs, &model_name, &field_name, &selection).await?.into())
    }
}

/// The body of `_existing_selection_data()`: the selection data of the given
/// model, by field and value, as a dict `{value: row_values}`.
pub(crate) async fn existing_selection_data_impl(
    recs: &Records,
    model_name: &str,
    field_name: &str,
) -> OdooResult<Object> {
    let query = "SELECT s.*, s.name->>'en_US' AS name
                 FROM ir_model_fields_selection s
                 JOIN ir_model_fields f ON s.field_id=f.id
                 WHERE f.model=%s and f.name=%s";
    let cr = recs.env().cr();
    cr.execute(query, &[Value::from(model_name), Value::from(field_name)]).await?;
    let mut result = Object::new();
    for row in cr.dictfetchall().await? {
        let value = row.get("value").cloned().unwrap_or(Value::Null).to_string();
        result.insert(value, Value::Object(row));
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_existing_selection_data(model_name, field_name)` (ir_model.py:1881).
    pub async fn _existing_selection_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        Ok(Ret::Value(existing_selection_data_impl(recs, &model_name, &field_name).await?.into()))
    }
}

// ---------------------------------------------------------------------------
// create / write (ir_model.py:1894-1957).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(vals_list)` (ir_model.py:1895) -- `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list: Vec<Object> = match vals_value {
            Value::Object(_) => vec![Object::from_value(&vals_value)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_value)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in items {
                    vals_list.push(Object::from_value(&item)?);
                }
                vals_list
            }
        };
        // Python: `field_ids = {vals['field_id'] for vals in vals_list}` (a set)
        let mut field_ids: Vec<i64> = Vec::new();
        for vals in &vals_list {
            let field_id = vals.get("field_id").and_then(Value::to_i64).unwrap_or_default();
            if !field_ids.contains(&field_id) {
                field_ids.push(field_id);
            }
        }
        let mut field_names: Vec<(String, String)> = Vec::new(); // Python keeps a set of pairs
        for field in recs.model("ir.model.fields").browse(field_ids.clone()).iter() {
            let model = field.get("model").await?.to_string();
            let name = field.get("name").await?.to_string();
            if !field_names.contains(&(model.clone(), name.clone())) {
                field_names.push((model, name));
            }
            let state = field.get("state").await?;
            if state != v!("manual") {
                return Err(OdooError::user(
                    "Properties of base fields cannot be altered in this manner! \
                     Please modify them through Python code, \
                     preferably through a custom addon!",
                ));
            }
        }
        let ret = cx.call_super(recs, args, kwargs).await?;
        let created = match ret {
            Ret::Records(created) => created,
            _ => return Err(OdooError::internal("create did not return records")),
        };

        let registry = recs.env().registry();
        let mut model_names: Vec<String> = Vec::new(); // an ordered set
        for (model, name) in &field_names {
            let name_in_fields = registry
                .get_model(model)
                .map(|class| class.field(name).is_some())
                .unwrap_or(false);
            if registry.contains(model) && name_in_fields && !model_names.contains(model) {
                model_names.push(model.clone());
            }
        }
        if !model_names.is_empty() {
            // setup models; this re-initializes model in registry
            recs.env().flush_all().await?;
            // Python: `self.pool._setup_models__(self.env.cr, model_names)`
            setup_models_stub(recs, &model_names).await?;
        }

        Ok(Ret::Records(created))
    }
}

odoo_orm::method! {
    /// `write(vals)` (ir_model.py:1918).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if recs.is_empty() {
            return Ok(v!(true).into());
        }

        if !recs.env().is_admin().await? {
            for record in recs.iter() {
                let state = record.recs("field_id").await?.get("state").await?;
                if state != v!("manual") {
                    return Err(OdooError::user(
                        "Properties of base fields cannot be altered in this manner! \
                         Please modify them through Python code, \
                         preferably through a custom addon!",
                    ));
                }
            }
        }

        let new_value = vals.get("value").cloned();
        if let Some(new_value) = &new_value {
            for selection in recs.iter() {
                let old_value = selection.get("value").await?;
                if old_value.py_eq(new_value) {
                    continue;
                }
                let field_id = selection.recs("field_id").await?;
                let store = field_id.get("store").await?;
                if store.is_truthy() {
                    // in order to keep the cache consistent, flush the
                    // corresponding field, and invalidate it from cache
                    let model_name = field_id.get("model").await?.to_string();
                    let fname = field_id.get("name").await?.to_string();
                    let model = recs.env().model(&model_name);
                    model.invalidate_model(Some(&[fname.as_str()]), true).await?;
                    // replace the value by the new one in the field's corresponding column
                    let table = model.class().table();
                    let cr = recs.env().cr();
                    let sql = SQL::format(
                        "UPDATE %s SET %s=%s WHERE %s=%s",
                        [
                            SQL::identifier(&table)?.into(),
                            SQL::identifier(&fname)?.into(),
                            SqlArg::Value(new_value.clone()),
                            SQL::identifier(&fname)?.into(),
                            SqlArg::Value(old_value.clone()),
                        ],
                    )?;
                    cr.execute_sql(&sql).await?;
                }
            }
        }

        // Python: `result = super().write(vals)` -- the normalized dict
        let normalized_args = [Value::Object(vals.clone())];
        let result = cx.call_super(recs, &normalized_args, kwargs).await?;

        // setup models; this re-initializes model in registry
        recs.env().flush_all().await?;
        let field_ids = recs.mapped_recs("field_id").await?;
        let model_ids = field_ids.mapped_recs("model_id").await?;
        let model_names: Vec<String> =
            unique_strings(model_ids.mapped("model").await?.iter().map(Value::to_string).collect());
        // Python: `self.pool._setup_models__(self.env.cr, model_names)`
        setup_models_stub(recs, &model_names).await?;

        Ok(result)
    }
}

/// `OrderedSet(strings)`: deduplicated, first occurrence order kept.
pub(crate) fn unique_strings(values: Vec<String>) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for value in values {
        if !seen.contains(&value) {
            seen.push(value);
        }
    }
    seen
}

// ---------------------------------------------------------------------------
// unlink and the ondelete policies (ir_model.py:1959-2084).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_unlink_if_manual()` (ir_model.py:1960) -- `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_if_manual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("force_delete").is_some_and(Value::is_truthy) {
            return Ok(Ret::None);
        }
        // Prevent manual deletion of module columns
        if recs.env().registry().ready {
            for selection in recs.iter() {
                let state = selection.recs("field_id").await?.get("state").await?;
                if state != v!("manual") {
                    return Err(OdooError::user(
                        "Properties of base fields cannot be altered in this manner! \
                         Please modify them through Python code, \
                         preferably through a custom addon!",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `unlink()` (ir_model.py:1972).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let field_ids = recs.mapped_recs("field_id").await?;
        let model_ids = field_ids.mapped_recs("model_id").await?;
        let model_names: Vec<String> =
            unique_strings(model_ids.mapped("model").await?.iter().map(Value::to_string).collect());
        process_ondelete_impl(recs).await?;
        let result = cx.call_super(recs, args, kwargs).await?;

        // Reload registry for normal unlink only. For module uninstall, the
        // reload is done independently in odoo.modules.loading.
        if recs.env().registry().uninstalling_modules.is_empty() {
            // setup models; this re-initializes model in registry
            recs.env().flush_all().await?;
            // Python: `self.pool._setup_models__(self.env.cr, model_names)`
            setup_models_stub(recs, &model_names).await?;
        }

        Ok(result)
    }
}

/// The `safe_write` closure of `_process_ondelete`.
async fn safe_write(recs: &Records, records: &Records, fname: &str, value: Value) -> OdooResult<()> {
    if records.is_empty() {
        return Ok(());
    }
    let mut vals = Object::new();
    vals.insert(fname.to_string(), value);
    let write_result = recs
        .env()
        .cr()
        .in_savepoint(|_cr| {
            let records = records.clone();
            let vals = vals.clone();
            async move { records.write(vals).await }
        })
        .await;
    match write_result {
        Ok(()) => Ok(()),
        Err(_) => {
            // going through the ORM failed, probably because of an exception
            // in an override or possibly a constraint (Python logs at runbot level)
            log::warn!(
                target: "odoo.addons.base.models.ir_model",
                "Could not fulfill ondelete action for field {}.{}, attempting ORM bypass...",
                records.model_name(),
                fname,
            );
            // if this fails then we're shit out of luck and there's nothing
            // we can do except fix on a case-by-case basis
            convert_to_column_insert_bypass_stub(recs, records, fname).await
        }
    }
}

/// The body of `_process_ondelete()`: process the 'ondelete' of the given
/// selection values.
pub(crate) async fn process_ondelete_impl(recs: &Records) -> OdooResult<()> {
    for selection in recs.iter() {
        // The field may exist in database but not in registry. In this case
        // we allow the field to be skipped, but for production this should
        // be handled through a migration script. The ORM will take care of
        // the orphaned 'ir.model.fields' down the stack, and will log a
        // warning prompting the developer to write a migration script.
        let field_id = selection.recs("field_id").await?;
        let model_name = field_id.get("model").await?.to_string();
        let fname = field_id.get("name").await?.to_string();
        let Some(class) = recs.env().registry().get(&model_name) else {
            continue;
        };
        let model = recs.env().model(&model_name);
        let Some(field) = class.field(&fname).cloned() else {
            continue;
        };
        if field.store != Some(true) || !class.meta.auto {
            continue;
        }

        // Field changed its type, skip it.
        if field.ty != FieldType::Selection && field.ty != FieldType::Reference {
            continue;
        }

        // Python: `ondelete = (field.ondelete or {}).get(selection.value)` --
        // the `{value: policy}` map of the Selection parameter
        let value = selection.get("value").await?;
        let mut ondelete: Option<String> = match &field.args {
            FieldArgs::Selection { ondelete, .. } => ondelete
                .as_ref()
                .and_then(|policies| {
                    policies.iter().find(|(key, _)| Value::from(key.as_str()).py_eq(&value))
                })
                .map(|(_, policy)| policy.clone()),
            _ => None,
        };
        // special case for custom fields
        if ondelete.is_none() && field.manual && field.required != Some(true) {
            ondelete = Some("set null".to_string());
        }

        let Some(ondelete) = ondelete else {
            // nothing to do, the selection does not come from a field extension
            continue;
        };

        let company_dependent = field_id.get("company_dependent").await?.is_truthy();
        let companies = if company_dependent {
            recs.env().companies().await?
        } else {
            recs.env().company().await?
        };
        for company in companies.iter() {
            // make a company-specific env for the Model and selection
            let company_id = company.get("id").await?.to_i64().unwrap_or_default();
            let company_recs = recs.env().model("res.company").browse(company_id);
            let model = model.with_company(&company_recs).await?;
            let selection = selection.with_company(&company_recs).await?;
            // Python: `if callable(ondelete): ondelete(selection._get_records())` --
            // the port's Selection parameter carries string policies only
            // (callables are dropped, see the status file)
            if ondelete == "set null" {
                let records = get_records_impl(&selection).await?;
                safe_write(recs, &records, &fname, Value::from(false)).await?;
            } else if ondelete == "set default" {
                let default_value = match &field.default {
                    Some(MethodSpec::Static(value)) => value.clone(),
                    Some(MethodSpec::Name(name)) => {
                        let ret = model.call(name, &[], &Object::new()).await?;
                        ret_value(ret, "default")?
                    }
                    _ => Value::Null,
                };
                let value = field.convert_to_write(&default_value, &model).await?;
                let records = get_records_impl(&selection).await?;
                safe_write(recs, &records, &fname, value).await?;
            } else if let Some(fixed) = ondelete.strip_prefix("set ") {
                let records = get_records_impl(&selection).await?;
                safe_write(recs, &records, &fname, Value::from(fixed)).await?;
            } else if ondelete == "cascade" {
                get_records_impl(&selection).await?.unlink().await?;
            } else {
                // this shouldn't happen... simply a sanity check
                return Err(OdooError::internal(format!(
                    "The ondelete policy \"{}\" is not valid for field \"{}\"",
                    ondelete,
                    selection,
                )));
            }
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_process_ondelete()` (ir_model.py:1986): process the 'ondelete' of the
    /// given selection values.
    pub async fn _process_ondelete(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        process_ondelete_impl(recs).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_records()` (ir_model.py:2061): return the records having 'self'
    /// as a value.
    pub async fn _get_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(get_records_impl(recs).await?.into())
    }
}

/// The body of `_get_records()`.
pub(crate) async fn get_records_impl(recs: &Records) -> OdooResult<Records> {
    recs.ensure_one()?;
    let field_id = recs.recs("field_id").await?;
    let model_name = field_id.get("model").await?.to_string();
    let fname = field_id.get("name").await?.to_string();
    let model = recs.env().model(&model_name);
    model.flush_model(Some(&[fname.as_str()])).await?;
    let table = model.class().table();
    let cr = recs.env().cr();
    let value = recs.get("value").await?;
    if field_id.get("company_dependent").await?.is_truthy() {
        // company-dependent fields are stored as jsonb (e.g; {company_id: value})
        let company = recs.env().company().await?;
        let cid = company.get("id").await?.to_i64().unwrap_or_default().to_string();
        let sql = SQL::format(
            "SELECT id FROM %s WHERE %s ->> %s = %s",
            [
                SQL::identifier(&table)?.into(),
                SQL::identifier(&fname)?.into(),
                SqlArg::Value(Value::from(cid)),
                SqlArg::Value(value),
            ],
        )?;
        cr.execute_sql(&sql).await?;
    } else {
        // normal selection fields are stored as general datatype
        let sql = SQL::format(
            "SELECT id FROM %s WHERE %s = %s",
            [
                SQL::identifier(&table)?.into(),
                SQL::identifier(&fname)?.into(),
                SqlArg::Value(value),
            ],
        )?;
        cr.execute_sql(&sql).await?;
    }
    let rows = cr.fetchall().await?;
    let ids: Vec<Id> = rows.iter().filter_map(|row| row.first().and_then(Value::to_i64)).map(Id::Db).collect();
    Ok(model.browse(ids))
}

// ---------------------------------------------------------------------------
// Stubs -- the single `todo!()` lines the integrator replaces (the call flow
// around them is complete).
// ---------------------------------------------------------------------------

/// Python `upsert_en(self, cols, rows, ['field_id', 'value'])`
/// (ir_model.py:1810) -- module-level helper of unit base-ir-model.
async fn upsert_en_stub(recs: &Records, cols: &[&str], rows: &[Vec<Value>]) -> OdooResult<Vec<i64>> {
    let _ = (recs, cols, rows);
    todo!("TODO(port): ir_model.py:1810 uses the module-level upsert_en (unit base-ir-model)")
}

/// Python `self.pool.post_init(mark_modified, self.browse(ids), cols[2:])`
/// (ir_model.py:1811) -- `mark_modified` is a module-level helper of unit
/// base-ir-model.
async fn post_init_mark_modified_stub(recs: &Records, ids: Vec<i64>, fnames: Vec<&str>) -> OdooResult<()> {
    let _ = (recs, ids, fnames);
    todo!("TODO(port): ir_model.py:1811 uses pool.post_init(mark_modified) (unit base-ir-model)")
}

/// Python `field._selection_modules(model)` (ir_model.py:1829) -- unit
/// orm-fields-1 (orm/fields_selection.py:183).
async fn selection_modules_stub(
    recs: &Records,
    field: &odoo_orm::fields::FieldDef,
) -> OdooResult<Vec<(Value, Vec<Value>)>> {
    let _ = (recs, field);
    todo!("TODO(port): ir_model.py:1829 uses Field._selection_modules (unit orm-fields-1)")
}

/// Python `selection_xmlid(m, field.model_name, field.name, value)`
/// (ir_model.py:1831) -- module-level helper of unit base-ir-model.
fn selection_xmlid_stub(module: &str, model_name: &str, field_name: &str, value: &str) -> String {
    let _ = (module, model_name, field_name, value);
    todo!("TODO(port): ir_model.py:1831 uses the module-level selection_xmlid (unit base-ir-model)")
}

/// Python `query_insert(self.env.cr, self._table, rows_to_insert)`
/// (ir_model.py:1868) -- module-level helper of unit base-ir-model.
async fn query_insert_stub(recs: &Records, table: &str, rows: &[Object]) -> OdooResult<Vec<i64>> {
    let _ = (recs, table, rows);
    todo!("TODO(port): ir_model.py:1868 uses the module-level query_insert (unit base-ir-model)")
}

/// Python `query_update(self.env.cr, self._table, row, ['id'])`
/// (ir_model.py:1874) -- module-level helper of unit base-ir-model.
async fn query_update_stub(recs: &Records, table: &str, row: &Object) -> OdooResult<()> {
    let _ = (recs, table, row);
    todo!("TODO(port): ir_model.py:1874 uses the module-level query_update (unit base-ir-model)")
}

/// Python `self.pool._setup_models__(self.env.cr, model_names)` (ir_model.py:1914,
/// 1955, 1982) -- the registry is shared as an `Arc` and `setup_models` takes
/// `&mut Registry`; unit orm-registry owns the handoff.
async fn setup_models_stub(recs: &Records, model_names: &[String]) -> OdooResult<()> {
    let _ = (recs, model_names);
    todo!("TODO(port): ir_model.py uses registry._setup_models__ (needs &mut Registry; unit orm-registry)")
}

/// Python: the ORM bypass of `safe_write` (ir_model.py:2003-2010) -- uses
/// `Field.convert_to_column_insert`, unit orm-fields-1.
async fn convert_to_column_insert_bypass_stub(
    recs: &Records,
    records: &Records,
    fname: &str,
) -> OdooResult<()> {
    let _ = (recs, records, fname);
    todo!("TODO(port): ir_model.py:2007 uses Field.convert_to_column_insert (unit orm-fields-1)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_unique_strings() {
        // Python `OrderedSet(...)`: deduplicated, first occurrence order kept
        let values = unique_strings(vec![
            "res.partner".to_string(),
            "res.users".to_string(),
            "res.partner".to_string(),
        ]);
        assert_eq!(values, vec!["res.partner".to_string(), "res.users".to_string()]);
    }
}
