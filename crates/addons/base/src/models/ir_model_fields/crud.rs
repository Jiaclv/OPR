//! Port of `odoo/addons/base/models/ir_model.py` lines 979-1315: the lookup,
//! drop/update and CRUD methods of `IrModelFields` (unit base-ir-model-fields).

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::fields::{field_key, FieldArgs, FieldKey, FieldType};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;
use odoo_tools::sql::{CursorSqlExt, SQL};

use super::ret_value;

// ---------------------------------------------------------------------------
// Lookup (ir_model.py:979-990).
// ---------------------------------------------------------------------------

/// The body of `_get()`: the (sudoed) `ir.model.fields` record with the given
/// model and name; an empty recordset when there is none.
pub(crate) async fn get_impl(recs: &Records, model_name: &Value, name: &Value) -> OdooResult<Records> {
    // Python: `field_id = model_name and name and self._get_ids(model_name).get(name)`
    let field_id = if model_name.is_truthy() && name.is_truthy() {
        let mapping = get_ids_impl(recs, model_name).await?;
        mapping.get(name.as_str().unwrap_or_default()).cloned().unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    let ids: Vec<Id> = field_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default();
    Ok(recs.sudo(true).browse(ids))
}

odoo_orm::method! {
    /// `_get(model_name, name)` (ir_model.py:979): return the (sudoed)
    /// `ir.model.fields` record with the given model and name. The result may
    /// be an empty recordset if the model is not found.
    pub async fn _get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Null)?;
        let name: Value = p.get("name", Value::Null)?;
        p.done()?;
        Ok(get_impl(recs, &model_name, &name).await?.into())
    }
}

/// The body of `_get_ids()`: the model's field ids, keyed by field name.
pub(crate) async fn get_ids_impl(recs: &Records, model_name: &Value) -> OdooResult<Object> {
    let cr = recs.env().cr();
    cr.execute("SELECT name, id FROM ir_model_fields WHERE model=%s", &[model_name.clone()]).await?;
    let mut result = Object::new();
    for row in cr.fetchall().await? {
        let mut items = row.into_iter();
        let name = items.next().unwrap_or(Value::Null);
        let id = items.next().unwrap_or(Value::Null);
        result.insert(name.to_string(), id);
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_get_ids(model_name)` (ir_model.py:987) -- `@api.ormcache('model_name', cache='stable')`.
    pub async fn _get_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: Value = p.get("model_name", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(get_ids_impl(recs, &model_name).await?.into()))
    }
}

// ---------------------------------------------------------------------------
// Column drops (ir_model.py:992-1025).
// ---------------------------------------------------------------------------

/// The `relation` of a many2many field definition, if any.
fn m2m_relation(field: &odoo_orm::fields::FieldDef) -> Option<String> {
    match &field.args {
        FieldArgs::Many2many { relation, .. } => relation.clone(),
        _ => None,
    }
}

/// The body of `_drop_column()`.
pub(crate) async fn drop_column_impl(recs: &Records) -> OdooResult<Value> {
    let mut tables_to_drop: Vec<String> = Vec::new(); // an ordered set
    let cr = recs.env().cr().clone();
    for field in recs.iter() {
        let name = field.get("name").await?.to_string();
        if odoo_orm::models_write::MAGIC_COLUMNS.contains(&name.as_str()) {
            continue;
        }
        let field_model = field.get("model").await?.to_string();
        let model = if recs.env().registry().contains(&field_model) {
            Some(recs.env().model(&field_model))
        } else {
            None
        };
        let is_model = model.is_some();
        let store = field.get("store").await?;
        if store.is_truthy() {
            if let Some(model) = &model {
                let table = model.class().table();
                if odoo_tools::sql::column_exists(&cr, &table, &name).await?
                    && matches!(
                        odoo_tools::sql::table_kind(&cr, &table).await?,
                        Some(odoo_tools::sql::TableKind::Regular)
                    )
                {
                    let sql = SQL::format(
                        "ALTER TABLE %s DROP COLUMN %s CASCADE",
                        [SQL::identifier(&table)?.into(), SQL::identifier(&name)?.into()],
                    )?;
                    cr.execute_sql(&sql).await?;
                }
            }
            let state = field.get("state").await?;
            let ttype = field.get("ttype").await?;
            if state == v!("manual") && ttype == v!("many2many") {
                // Python: `field.relation_table or (is_model and model._fields[field.name].relation)`
                let relation_table = field.get("relation_table").await?;
                let rel_name = if relation_table.is_truthy() {
                    Some(relation_table.to_string())
                } else {
                    model.as_ref().and_then(|m| m.class().field(&name)).and_then(m2m_relation)
                };
                // Python may collect a falsy name here; dropping would fail on
                // it anyway, so only a resolved table name is collected
                if let Some(rel_name) = rel_name {
                    if !tables_to_drop.contains(&rel_name) {
                        tables_to_drop.push(rel_name);
                    }
                }
            }
        }
        let state = field.get("state").await?;
        if state == v!("manual") && is_model {
            // Python: `model_cls = self.env.registry[model._name]; pop_field(model_cls, field.name)`
            pop_field_stub(recs, &field_model, &name).await?;
        }
    }

    if !tables_to_drop.is_empty() {
        // drop the relation tables that are not used by other fields
        let tables = Value::Tuple(tables_to_drop.iter().map(|t| Value::from(t.as_str())).collect());
        let ids = Value::Tuple(recs.ids().iter().map(Id::to_value).collect());
        cr.execute(
            "SELECT relation_table FROM ir_model_fields
                WHERE relation_table IN %s AND id NOT IN %s",
            &[tables, ids],
        )
        .await?;
        let tables_to_keep: Vec<String> = cr
            .fetchall()
            .await?
            .iter()
            .filter_map(|row| row.first())
            .map(Value::to_string)
            .collect();
        for rel_name in &tables_to_drop {
            if !tables_to_keep.contains(rel_name) {
                let sql = SQL::format("DROP TABLE %s", [SQL::identifier(rel_name)?.into()])?;
                cr.execute_sql(&sql).await?;
            }
        }
    }

    Ok(v!(true))
}

odoo_orm::method! {
    /// `_drop_column()` (ir_model.py:992).
    pub async fn _drop_column(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(drop_column_impl(recs).await?.into())
    }
}

// ---------------------------------------------------------------------------
// Preparing an update / removal (ir_model.py:1027-1114).
// ---------------------------------------------------------------------------

/// Python `str(field)`: `model.field`.
fn field_display(key: &FieldKey) -> String {
    format!("{}.{}", key.0, key.1)
}

/// The body of `_prepare_update()`: check whether the fields in ``recs`` may
/// be modified or removed, and return the recordset to update/delete (Python
/// rebinds `self`).
pub(crate) async fn prepare_update_impl(recs: &Records) -> OdooResult<Records> {
    let force_delete = recs.env().context().get("force_delete").is_some_and(Value::is_truthy);
    if !force_delete {
        for record in recs.iter() {
            let state = record.get("state").await?;
            if state != v!("manual") {
                return Err(OdooError::user(
                    "This column contains module data and cannot be removed!",
                ));
            }
        }
    }

    let registry = Arc::clone(recs.env().registry());
    let mut records: Records = recs.clone(); // all the records to delete
    let mut fields_: Vec<FieldKey> = Vec::new(); // an ordered set
    let mut failed_dependencies: Vec<(FieldKey, FieldKey)> = Vec::new();

    for record in recs.iter() {
        let record_model = record.get("model").await?.to_string();
        let record_name = record.get("name").await?.to_string();
        let Some(class) = registry.get(&record_model) else { continue };
        let Some(field) = class.field(&record_name) else { continue };
        let key = field_key(&field.model_name, &field.name);
        if !fields_.contains(&key) {
            fields_.push(key.clone());
        }
        for dep in registry.get_dependent_fields(&key)? {
            let dep_field = registry.get_model(&dep.0)?.get_field(&dep.1)?.clone();
            if dep_field.manual {
                failed_dependencies.push((key.clone(), dep));
            } else if dep_field.inherited {
                if !fields_.contains(&dep) {
                    fields_.push(dep.clone());
                }
                let dep_recs =
                    get_impl(recs, &Value::from(dep.0.as_str()), &Value::from(dep.1.as_str())).await?;
                records = records.union_one(&dep_recs)?;
            }
        }
    }

    {
        let inverses = registry.field_inverses()?;
        for key in &fields_ {
            for inverse in inverses.get(key) {
                let inverse_field = registry.get_model(&inverse.0)?.get_field(&inverse.1)?.clone();
                if inverse_field.manual && inverse_field.ty == FieldType::One2many {
                    failed_dependencies.push((key.clone(), inverse.clone()));
                }
            }
        }
    }

    let mut self_ = records;
    if !failed_dependencies.is_empty() {
        if !force_delete {
            let (field, dep) = &failed_dependencies[0];
            return Err(OdooError::user(format!(
                "The field '{}' cannot be removed because the field '{}' depends on it.",
                field_display(field),
                field_display(dep),
            )));
        } else {
            let mut extra = Vec::with_capacity(failed_dependencies.len());
            for (_, dep) in &failed_dependencies {
                extra.push(get_impl(recs, &Value::from(dep.0.as_str()), &Value::from(dep.1.as_str())).await?);
            }
            self_ = self_.union(extra)?;
        }
    }

    let records = self_
        .filtered(|record| {
            Box::pin(async move { Ok(record.get("state").await? == v!("manual")) })
        })
        .await?;
    if records.is_empty() {
        return Ok(self_);
    }

    // remove pending write of this field
    // DLE P16: if there are pending updates of the field we currently try to
    // unlink, pop them out from the cache (test `test_unlink_with_dependant`)
    for record in records.iter() {
        let record_model = record.get("model").await?.to_string();
        let record_name = record.get("name").await?.to_string();
        let field = recs.env().registry().get(&record_model).and_then(|c| c.field(&record_name));
        if field.is_some() {
            // Python: `self.env._field_dirty.pop(field)`
            field_dirty_pop_stub(recs, &record_model, &record_name).await?;
        }
    }
    // remove fields from registry, and check that views are not broken
    let mut fields_removed: Vec<String> = Vec::new(); // Python str(field) of the popped fields
    let mut domain_values: Vec<Value> = Vec::new();
    for record in records.iter() {
        let record_model = record.get("model").await?.to_string();
        let record_name = record.get("name").await?.to_string();
        let field = recs.env().registry().get(&record_model).and_then(|c| c.field(&record_name));
        if let Some(field) = field {
            fields_removed.push(field.display_name());
        }
        domain_values.push(v!(["arch_db", "like", record_name.clone()]));
        // Python: `pop_field(self.env.registry[record.model], record.name)`
        pop_field_stub(recs, &record_model, &record_name).await?;
    }
    // Python: `domain = Domain.OR([('arch_db', 'like', record.name)] for record in records)`
    let domain = Value::from_vec(domain_values);
    let views = recs.env().model("ir.ui.view").search(&domain, 0, None, None).await?;
    let mut failing_view: Option<String> = None;
    for view in views.iter() {
        if view.call("_check_xml", &[], &Object::new()).await.is_err() {
            failing_view = Some(view.get("name").await?.to_string());
            break;
        }
    }
    if let Some(view_name) = failing_view {
        if !force_delete {
            return Err(OdooError::user(format!(
                "Cannot rename/delete fields that are still present in views:\nFields: [{}]\nView: {}",
                fields_removed.join(", "),
                view_name,
            )));
        } else {
            // uninstall mode
            log::warn!(
                target: "odoo.addons.base.models.ir_model",
                "The following fields were force-deleted to prevent a registry crash {} the following view might be broken {}",
                fields_removed.join(", "),
                view_name,
            );
        }
    }
    if recs.env().registry().uninstalling_modules.is_empty() {
        // the registry has been modified, restore it
        // Python: `self.pool._setup_models__(self.env.cr)`
        setup_models_stub(recs).await?;
    }

    Ok(self_)
}

odoo_orm::method! {
    /// `_prepare_update()` (ir_model.py:1027): check whether the fields in
    /// ``self`` may be modified or removed. This method prevents the
    /// modification/deletion of many2one fields that have an inverse one2many,
    /// for instance.
    pub async fn _prepare_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(prepare_update_impl(recs).await?.into())
    }
}

// ---------------------------------------------------------------------------
// unlink (ir_model.py:1116-1160).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `unlink()` (ir_model.py:1116).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(v!(true).into());
        }

        // prevent screwing up fields that depend on these fields
        let recs = prepare_update_impl(recs).await?;

        // determine registry fields corresponding to self
        let registry = Arc::clone(recs.env().registry());
        let mut fields: Vec<FieldKey> = Vec::new(); // an ordered set
        for record in recs.iter() {
            let model = record.get("model").await?.to_string();
            let name = record.get("name").await?.to_string();
            if let Some(class) = registry.get(&model) {
                if let Some(field) = class.field(&name) {
                    let key = field_key(&field.model_name, &field.name);
                    if !fields.contains(&key) {
                        fields.push(key);
                    }
                }
            }
        }

        // clean the registry from the fields to remove
        // Python: `assert self.env.registry is self.pool`
        recs.env().transaction().will_change_registry();
        // Python: `self.pool._discard_fields(fields)`
        discard_fields_stub(&registry, &fields)?;

        // discard the removed fields from fields to compute
        let env = recs.env();
        for field in &fields {
            if env.fields_to_compute().contains(field) {
                let to_compute = env.records_to_compute(field)?;
                env.remove_to_compute(field, &to_compute)?;
            }
        }

        let model_names: Vec<Value> = recs.mapped("model").await?;
        drop_column_impl(&recs).await?;
        let res = cx.call_super(&recs, args, kwargs).await?;

        // The field we just deleted might be inherited, and the registry is
        // inconsistent in this case; therefore we reload the registry.
        // Beware: when renaming a field, method write() calls unlink() on the
        // corresponding inherited fields with 'force_delete' in context, and
        // method write() itself is in charge of cleaning up the registry. If
        // done here, the field to be renamed regenerates an inherited field
        // below, and we end up with two records for the inherited field: one
        // with the old name, and one with the new name.
        let force_delete = env.context().get("force_delete").is_some_and(Value::is_truthy);
        if !force_delete && env.registry().uninstalling_modules.is_empty() {
            // setup models; this re-initializes models in registry
            env.flush_all().await?;
            let names: Vec<String> = model_names.iter().map(Value::to_string).collect();
            // Python: `models = self.pool.descendants(model_names, '_inherits')`
            let descendants = env.registry().descendants(&names, &["_inherits"])?;
            let mut context = env.context().clone();
            context.insert("update_custom_fields".to_string(), Value::from(true));
            // Python: `self.pool._setup_models__(self.env.cr, model_names)`
            //         `self.pool.init_models(self.env.cr, models, context)`
            setup_models_and_init_models_stub(&recs, &names, &descendants, &context).await?;
        }

        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// create (ir_model.py:1163-1215).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(vals_list)` (ir_model.py:1163) -- `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list: Vec<Object> = match vals_value {
            // backward compatibility: `vals_list` may be a dictionary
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

        for vals in vals_list.iter_mut() {
            if let Some(index) = vals.get_mut("index") {
                // Python: `'btree' if vals['index'] is True else vals['index'] or None`
                if matches!(index, Value::Bool(true)) {
                    *index = v!("btree");
                } else if !index.is_truthy() {
                    *index = Value::Null;
                }
            }
            let translate_deprecated = vals.get("translate").is_some_and(Value::is_truthy)
                && !matches!(vals.get("translate"), Some(Value::Str(_)));
            if translate_deprecated {
                log::warn!(
                    target: "odoo.addons.base.models.ir_model",
                    "Deprecated since Odoo 19, ir.model.fields.translate becomes Selection, the value should be a string"
                );
                let ttype = vals.get("ttype").cloned().unwrap_or(Value::Null);
                let translate = if ttype == v!("html") { "html_translate" } else { "standard" };
                vals.insert("translate".to_string(), v!(translate));
            }
            if let Some(model_id) = vals.get("model_id").cloned() {
                let model_from_id = recs
                    .model("ir.model")
                    .browse(model_id.to_i64().unwrap_or_default())
                    .get("model")
                    .await?;
                match vals.get("model") {
                    Some(model) if model.is_truthy() => {
                        if !model.py_eq(&model_from_id) {
                            return Err(OdooError::validation(format!(
                                "Inconsistent values: model={} does not match model_id={}.",
                                model.py_repr(),
                                model_id.py_repr(),
                            )));
                        }
                    }
                    _ => {
                        vals.insert("model".to_string(), model_from_id);
                    }
                }
            }
        }

        // for self._get_ids() in _update_selection()
        // we need to invalidate the cache before and after creation of the field
        recs.env().transaction().invalidate_ormcache("stable");
        // Python: `res = super().create(vals_list)` -- the normalized dicts
        let normalized: Vec<Value> = vals_list.iter().cloned().map(Value::Object).collect();
        let normalized_args = [Value::from_vec(normalized)];
        let ret = cx.call_super(recs, &normalized_args, kwargs).await?;
        let res = match ret {
            Ret::Records(res) => res,
            Ret::Value(_) => return Ok(ret),
            _ => return Err(OdooError::internal("create did not return records")),
        };
        recs.env().transaction().invalidate_ormcache("stable");
        let models: Vec<Value> = unique_values(res.mapped("model").await?);

        for vals in vals_list.iter() {
            let state = vals.get("state").cloned().unwrap_or(v!("manual"));
            if state == v!("manual") {
                let relation = vals.get("relation").cloned().unwrap_or(Value::Null);
                if relation.is_truthy() {
                    let ret = recs.model("ir.model").call("_get_id", &[relation.clone()], &Object::new()).await?;
                    let model_id = ret_value(ret, "_get_id")?;
                    if !model_id.is_truthy() {
                        return Err(OdooError::user(format!(
                            "Model {} does not exist!",
                            vals.get("relation").map(Value::py_repr).unwrap_or_default()
                        )));
                    }
                }

                let ttype = vals.get("ttype").cloned().unwrap_or(Value::Null);
                let store = vals.get("store").cloned().unwrap_or_else(|| v!(true));
                let related = vals.get("related").cloned().unwrap_or(Value::Null);
                if ttype == v!("one2many") && store.is_truthy() && !related.is_truthy() {
                    let relation_field = vals.get("relation_field").cloned().unwrap_or(Value::Null);
                    let relation = vals.get("relation").cloned().unwrap_or(Value::Null);
                    let domain = v!([
                        v!(["ttype", "=", "many2one"]),
                        v!(["model", "=", relation.clone()]),
                        v!(["name", "=", relation_field.clone()]),
                    ]);
                    if recs.search_count(&domain, None).await? == 0 {
                        return Err(OdooError::user(format!(
                            "Many2one {} on model {} does not exist!",
                            relation_field.py_repr(),
                            relation.py_repr(),
                        )));
                    }
                }
            }
        }

        if models.iter().any(|model| recs.env().registry().contains(&model.to_string())) {
            // setup models; this re-initializes model in registry
            recs.env().flush_all().await?;
            let names: Vec<String> = models.iter().map(Value::to_string).collect();
            // Python: `models = self.pool.descendants(models, '_inherits')`
            let descendants = recs.env().registry().descendants(&names, &["_inherits"])?;
            let mut context = recs.env().context().clone();
            context.insert("update_custom_fields".to_string(), Value::from(true));
            // Python: `self.pool._setup_models__(self.env.cr, models)`
            //         `self.pool.init_models(self.env.cr, models, context)`
            setup_models_and_init_models_stub(recs, &names, &descendants, &context).await?;
        }

        Ok(Ret::Records(res))
    }
}

/// `OrderedSet(iterable)`: the values, deduplicated, first occurrence order kept.
fn unique_values(values: Vec<Value>) -> Vec<Value> {
    let mut seen: Vec<Value> = Vec::new();
    for value in values {
        if !seen.iter().any(|seen| seen.py_eq(&value)) {
            seen.push(value);
        }
    }
    seen
}

// ---------------------------------------------------------------------------
// write (ir_model.py:1217-1315).
// ---------------------------------------------------------------------------

/// The body of `_get_writable_properties()`: the translated properties of the
/// model, the only ones writable on base fields.
pub(crate) async fn get_writable_properties_impl(recs: &Records) -> OdooResult<Vec<String>> {
    Ok(recs
        .class()
        .fields
        .values()
        .filter(|field| field.is_translated())
        .map(|field| field.name.clone())
        .collect())
}

odoo_orm::method! {
    /// `_get_writable_properties()` (ir_model.py:1217).
    pub async fn _get_writable_properties(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let names: Vec<Value> =
            get_writable_properties_impl(recs).await?.into_iter().map(Value::from).collect();
        Ok(Ret::Value(Value::from_vec(names)))
    }
}

odoo_orm::method! {
    /// `write(vals)` (ir_model.py:1220).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if recs.is_empty() {
            return Ok(v!(true).into());
        }
        let mut vals = vals;

        // if set, *one* column can be renamed here
        let mut column_rename: Option<(String, String, String, Value, Value)> = None;

        // names of the models to patch
        let mut patched_models: Vec<String> = Vec::new(); // a set

        let writable_properties = get_writable_properties_impl(recs).await?;
        let writable_properties_only =
            vals.keys().all(|field_name| writable_properties.contains(field_name));
        if !vals.is_empty() && !recs.is_empty() && !writable_properties_only {
            for item in recs.iter() {
                let state = item.get("state").await?;
                if state != v!("manual") {
                    return Err(OdooError::user(
                        "Properties of base fields cannot be altered in this manner! \
                         Please modify them through Python code, \
                         preferably through a custom addon!",
                    ));
                }

                let item_model_id = item.get("model_id").await?;
                let vals_model_id = vals.get("model_id").cloned().unwrap_or_else(|| item_model_id.clone());
                if !vals_model_id.py_eq(&item_model_id) {
                    return Err(OdooError::user("Changing the model of a field is forbidden!"));
                }

                let item_ttype = item.get("ttype").await?;
                let vals_ttype = vals.get("ttype").cloned().unwrap_or_else(|| item_ttype.clone());
                if !vals_ttype.py_eq(&item_ttype) {
                    return Err(OdooError::user(
                        "Changing the type of a field is not yet supported. \
                         Please drop it and create it again!",
                    ));
                }

                let item_model = item.get("model").await?.to_string();
                let item_name = item.get("name").await?;
                let obj = recs.env().registry().get(&item_model);
                let field = obj.as_ref().and_then(|class| class.field(&item_name.to_string()));
                let vals_name = vals.get("name").cloned().unwrap_or_else(|| item_name.clone());
                if !vals_name.py_eq(&item_name) {
                    // We need to rename the field
                    prepare_update_impl(&item).await?;
                    let ttype = item.get("ttype").await?;
                    if ttype == v!("one2many") || ttype == v!("many2many") || ttype == v!("binary") {
                        // those field names are not explicit in the database!
                    } else {
                        if column_rename.is_some() {
                            return Err(OdooError::user("Can only rename one field at a time!"));
                        }
                        let table = obj.map(|class| class.table()).unwrap_or_default();
                        column_rename = Some((
                            table,
                            item_name.to_string(),
                            vals_name.to_string(),
                            item.get("index").await?,
                            item.get("store").await?,
                        ));
                    }
                }

                // We don't check the 'state', because it might come from the context
                // (thus be set for multiple fields) and will be ignored anyway.
                if let Some(obj) = obj {
                    if field.is_some() && !patched_models.contains(&obj.name) {
                        patched_models.push(obj.name.clone());
                    }
                }
            }
        }

        // These shall never be written (modified)
        for column_name in ["model_id", "model", "state"] {
            vals.shift_remove(column_name);
        }

        if let Some(index) = vals.get_mut("index") {
            // Python: `'btree' if index is True or index == 'True' else index or None`
            if matches!(index, Value::Bool(true)) || index.as_str() == Some("True") {
                *index = v!("btree");
            } else if !index.is_truthy() {
                *index = Value::Null;
            }
        }

        let translate_deprecated = vals.get("translate").is_some_and(Value::is_truthy)
            && !matches!(vals.get("translate"), Some(Value::Str(_)));
        if translate_deprecated {
            log::warn!(
                target: "odoo.addons.base.models.ir_model",
                "Deprecated since Odoo 19, ir.model.fields.translate becomes Selection, the value should be a string"
            );
            let ttype = vals.get("ttype").cloned().unwrap_or(Value::Null);
            let translate = if ttype == v!("html") { "html_translate" } else { "standard" };
            vals.insert("translate".to_string(), v!(translate));
        }

        let state = recs.get("state").await?;
        if column_rename.is_some() && state == v!("manual") {
            // renaming a studio field, remove inherits fields
            // we need to set the uninstall flag to allow removing them
            let others = prepare_update_impl(recs).await?.difference(recs)?;
            others
                .with_context(vals! {"force_delete": true})
                .call("unlink", &[], &Object::new())
                .await?;
        }

        // Python: `res = super().write(vals)` -- the normalized dict
        let normalized_args = [Value::Object(vals.clone())];
        let res = cx.call_super(recs, &normalized_args, kwargs).await?;

        recs.env().flush_all().await?;

        if let Some((table, oldname, newname, index, stored)) = &column_rename {
            // rename column in database, and its corresponding index if present
            if stored.is_truthy() {
                let cr = recs.env().cr();
                let sql = SQL::format(
                    "ALTER TABLE %s RENAME COLUMN %s TO %s",
                    [
                        SQL::identifier(table)?.into(),
                        SQL::identifier(oldname)?.into(),
                        SQL::identifier(newname)?.into(),
                    ],
                )?;
                cr.execute_sql(&sql).await?;
                if index.is_truthy() {
                    let sql = SQL::format(
                        "ALTER INDEX %s RENAME TO %s",
                        [
                            SQL::identifier(&format!("{table}_{oldname}_index"))?.into(),
                            SQL::identifier(&format!("{table}_{newname}_index"))?.into(),
                        ],
                    )?;
                    cr.execute_sql(&sql).await?;
                }
            }
        }

        if column_rename.is_some() || !patched_models.is_empty() || writable_properties_only {
            // setup models, this will reload all manual fields in registry
            recs.env().flush_all().await?;
            let model_names: Vec<Value> = unique_values(recs.mapped("model").await?);
            let names: Vec<String> = model_names.iter().map(Value::to_string).collect();
            // Python: `self.pool._setup_models__(self.env.cr, model_names)`
            setup_models_with_names_stub(recs, &names).await?;
        }

        if !patched_models.is_empty() {
            // update the database schema of the models to patch
            // Python: `models = self.pool.descendants(patched_models, '_inherits')`
            let models = recs.env().registry().descendants(&patched_models, &["_inherits"])?;
            let mut context = recs.env().context().clone();
            context.insert("update_custom_fields".to_string(), Value::from(true));
            // Python: `self.pool.init_models(self.env.cr, models, context)`
            init_models_stub(recs, &models, &context).await?;
        }

        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// Stubs -- the single `todo!()` lines the integrator replaces (the call flow
// around them is complete).
// ---------------------------------------------------------------------------

/// Python `pop_field(self.env.registry[model._name], field.name)`
/// (ir_model.py:1014, 1090) -- the registry is shared as an `Arc` and
/// `pop_field` takes `&mut Registry`; unit orm-registry owns the handoff.
async fn pop_field_stub(recs: &Records, model_name: &str, field_name: &str) -> OdooResult<()> {
    let _ = (recs, model_name, field_name);
    todo!("TODO(port): ir_model.py uses model_classes.pop_field (needs &mut Registry; unit orm-registry)")
}

/// Python `self.env._field_dirty.pop(field)` (ir_model.py:1088) -- the live map
/// sits behind the transaction mutex (unit orm-core owns its API).
async fn field_dirty_pop_stub(recs: &Records, model_name: &str, field_name: &str) -> OdooResult<()> {
    let _ = (recs, model_name, field_name);
    todo!("TODO(port): ir_model.py:1088 uses env._field_dirty.pop (Transaction-internal map; unit orm-core)")
}

/// Python `self.pool._setup_models__(self.env.cr)` (ir_model.py:1112) -- needs
/// `&mut Registry`; unit orm-registry owns the handoff.
async fn setup_models_stub(recs: &Records) -> OdooResult<()> {
    let _ = recs;
    todo!("TODO(port): ir_model.py:1112 uses registry._setup_models__ (needs &mut Registry; unit orm-registry)")
}

/// Python `self.pool._discard_fields(fields)` (ir_model.py:1134) -- needs
/// `&mut Registry`; unit orm-registry owns the handoff.
fn discard_fields_stub(registry: &Arc<odoo_orm::registry::Registry>, fields: &[FieldKey]) -> OdooResult<()> {
    let _ = (registry, fields);
    todo!("TODO(port): ir_model.py:1134 uses registry._discard_fields (needs &mut Registry; unit orm-registry)")
}

/// Python `self.pool._setup_models__(self.env.cr, model_names)` +
/// `self.pool.init_models(self.env.cr, models, context)` (ir_model.py:1155/1158,
/// 1210/1213) -- need `&mut Registry`; unit orm-registry owns the handoff.
async fn setup_models_and_init_models_stub(
    recs: &Records,
    model_names: &[String],
    descendants: &[String],
    context: &Object,
) -> OdooResult<()> {
    let _ = (recs, model_names, descendants, context);
    todo!(
        "TODO(port): ir_model.py uses registry._setup_models__/init_models \
         (need &mut Registry; unit orm-registry)"
    )
}

/// Python `self.pool._setup_models__(self.env.cr, model_names)` (ir_model.py:1308).
async fn setup_models_with_names_stub(recs: &Records, model_names: &[String]) -> OdooResult<()> {
    let _ = (recs, model_names);
    todo!("TODO(port): ir_model.py:1308 uses registry._setup_models__ (needs &mut Registry; unit orm-registry)")
}

/// Python `self.pool.init_models(self.env.cr, models, context)` (ir_model.py:1313)
/// -- needs `&mut Registry`; unit orm-registry owns the handoff.
async fn init_models_stub(recs: &Records, model_names: &[String], context: &Object) -> OdooResult<()> {
    let _ = (recs, model_names, context);
    todo!("TODO(port): ir_model.py:1313 uses registry.init_models (needs &mut Registry; unit orm-registry)")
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

    /// An `ir.model.fields` recordset over a registry without a database (the
    /// lookups under test short-circuit before any SQL).
    fn test_recs() -> Records {
        let mut registry = Registry::init("base_ir_model_fields_crud_test", Vec::new());
        let class = Arc::new(ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields")));
        registry.set_model("ir.model.fields", Arc::clone(&class));
        let env = Environment::detached(Arc::new(registry));
        Records::new(env, class, ())
    }

    #[test]
    fn test_unique_values() {
        // Python `OrderedSet(...)`: deduplicated, first occurrence order kept
        let values = unique_values(vec![v!("a"), v!("b"), v!("a"), v!("c"), v!("b")]);
        assert_eq!(values, vec![v!("a"), v!("b"), v!("c")]);
    }

    #[test]
    fn test_field_display() {
        // Python `str(field)` is `model.field`
        assert_eq!(field_display(&("res.partner".to_string(), "name".to_string())), "res.partner.name");
    }

    #[test]
    fn test_get_short_circuit() {
        // Python: `field_id = model_name and name and self._get_ids(model_name).get(name)`
        // -- a falsy model name or field name yields the empty recordset before
        // any SQL runs
        let recs = test_recs();
        let empty = block_on(get_impl(&recs, &v!("res.partner"), &v!(""))).unwrap();
        assert!(empty.is_empty());
        let empty = block_on(get_impl(&recs, &v!(""), &v!("name"))).unwrap();
        assert!(empty.is_empty());
    }
}
