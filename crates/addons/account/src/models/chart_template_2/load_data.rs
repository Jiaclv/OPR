//! Port of `_load_data` of `AccountChartTemplate`
//! (`odoo/addons/account/models/chart_template.py` lines 607-765): the
//! `deref_values` resolver, the `delay` generator and the `_load_records`
//! loop.

use std::collections::{HashMap, HashSet};
use std::collections::VecDeque;

use odoo::prelude::*;
use odoo_orm::fields::{FieldArgs, FieldType};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_value, command_parts, is_command_code, rec_ids_value};

/// The memoization of `ref = cache(self.ref)` (chart_template.py:619): the
/// xml_ids resolved within one `_load_data` run.
type RefCache = HashMap<String, Records>;

method! {
    /// `_load_data(self, data)` (chart_template.py:607).
    ///
    /// Load all the data linked to the template into the database.
    ///
    /// The data can contain translation values (i.e. `name@fr_FR` to translate
    /// the name in French). An xml_id that doesn't contain a `.` will be
    /// treated as being linked to `account` and prefixed with the company's id
    /// (i.e. `cash` is interpreted as `account.1_cash` if the company's id is
    /// 1).
    ///
    /// :param data: Basically all the final data of records to create/update
    ///              for the chart of accounts. It is a mapping
    ///              {model: {xml_id: values}}.
    pub async fn _load_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data_value: Value = p.get("data", Value::Null)?;
        p.done()?;
        let data = data_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("data must be a dict of model data"))?;
        let created_records = load_data_body(recs, data).await?;
        Ok(Ret::Value(Value::Object(created_records)))
    }
}

/// The body of `_load_data` (chart_template.py:607-765).
///
/// The record ids a record key stands for are represented as their decimal
/// string in the data keys (a Python dict key may be `int`); an xml_id made
/// only of digits would be mistaken for an id — see the status file.
async fn load_data_body(recs: &Records, data: Object) -> OdooResult<Object> {
    // Referenced records are not deleted while loading, so their existence is
    // checked once (`ref = cache(self.ref)`)
    let mut ref_cache: RefCache = HashMap::new();

    // `for model, model_data in delay(list(deepcopy(data).items())):` — the
    // argument is already a deep copy (the dynamic call passed a clone); the
    // generator becomes a queue
    let mut queue: VecDeque<(String, Object)> = data
        .into_iter()
        .map(|(model, records)| {
            let records = records.as_object().cloned().unwrap_or_default();
            (model, records)
        })
        .collect();
    let mut created_models: HashSet<String> = HashSet::new();
    let mut created_records = Object::new();
    while let Some((model, mut model_data)) = queue.pop_front() {
        // `yet_to_be_created_models = [model for model, _data in all_data if _data]`
        let yet_to_be_created: Vec<String> = queue
            .iter()
            .filter(|(_, records)| !records.is_empty())
            .map(|(model, _)| model.clone())
            .collect();
        // `to_delay = defaultdict(dict)`
        let mut to_delay = Object::new();
        let xml_ids: Vec<String> = model_data.keys().cloned().collect();
        for xml_id in &xml_ids {
            let Some(vals) = model_data.get_mut(xml_id).and_then(Value::as_object_mut) else {
                continue;
            };
            let mut to_be_removed: Vec<String> = Vec::new();
            let field_items: Vec<(String, Value)> =
                vals.iter().map(|(fname, value)| (fname.clone(), value.clone())).collect();
            for (field_name, field_val) in field_items {
                let model_class = recs.env().try_model(&model)?;
                let field = model_class.class().fields.get(&field_name).cloned();
                if should_delay(
                    recs.env(),
                    &created_models,
                    &yet_to_be_created,
                    &model,
                    &field_name,
                    &field_val,
                    &[],
                ) {
                    // Default repartition lines will be created when we create
                    // account.tax. If we delay the creation of
                    // repartition_line_ids, then we must get rid of the defaults
                    if model == "account.tax"
                        && field_name.contains("repartition_line_ids")
                        && ref_recs(recs, xml_id, false).await?.is_empty()
                        && field_val
                            .as_slice()
                            .map(|elements| {
                                elements.iter().all(|element| {
                                    matches!(element, Value::Array(_) | Value::Tuple(_))
                                        && element.len().unwrap_or(0) > 0
                                        && element
                                            .as_slice()
                                            .and_then(|items| items.first())
                                            .map(|first| {
                                                first.as_i64().map(is_command_code).unwrap_or(false)
                                            })
                                            .unwrap_or(false)
                                })
                            })
                            .unwrap_or(false)
                    {
                        // `field_val = [Command.clear()] + field_val`
                        let mut new_val = vec![v!([5, 0, 0])];
                        if let Some(elements) = field_val.as_slice() {
                            new_val.extend(elements.iter().cloned());
                        }
                        delay_entry(&mut to_delay, xml_id, &field_name, Value::from_vec(new_val));
                    } else {
                        delay_entry(&mut to_delay, xml_id, &field_name, field_val);
                    }
                    to_be_removed.push(field_name.clone());
                }
                // the many2one_reference bookkeeping (chart_template.py:715-730)
                if let Some(field) = &field {
                    if field.ty == FieldType::Many2oneReference {
                        let Some(FieldArgs::Many2oneReference { model_field: Some(model_field_name) }) =
                            Some(&field.args)
                        else {
                            continue;
                        };
                        let model_field = model_class
                            .class()
                            .fields
                            .get(model_field_name)
                            .cloned()
                            .ok_or_else(|| OdooError::internal(format!("KeyError: {model_field_name:?}")))?;
                        let res_model = if let Some(related) = &model_field.related {
                            // `model_fname, path = model_field.related.split('.', 1)`
                            let (model_fname, path) = related.split_once('.').ok_or_else(|| {
                                OdooError::internal("the related field has no path to split")
                            })?;
                            let model_field = model_class
                                .class()
                                .fields
                                .get(model_fname)
                                .cloned()
                                .ok_or_else(|| OdooError::internal(format!("KeyError: {model_fname:?}")))?;
                            let model_field_value = require_val(vals, &model_field.name)?;
                            let model_id = if model_field_value.as_str().is_some() {
                                let record = ref_raise(recs, model_field_value.as_str().expect("checked")).await?;
                                Value::Int(record.int_ids()?.first().copied().unwrap_or_default())
                            } else {
                                model_field_value.clone()
                            };
                            // `self.env['ir.model'].browse(model_id).mapped(path)[0]`
                            let ir_model_id = model_id.as_i64().unwrap_or_default();
                            let ir_model = recs.env().model("ir.model").browse(vec![Id::Db(ir_model_id)]);
                            let mapped = ir_model.mapped(path).await?;
                            mapped
                                .first()
                                .cloned()
                                .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?
                        } else {
                            require_val(vals, &model_field.name)?.clone()
                        };
                        let res_model_name = res_model.as_str().map(str::to_string);
                        if let Some(res_model_name) = res_model_name {
                            if yet_to_be_created.iter().any(|m| *m == res_model_name) {
                                to_be_removed.push(model_field.name.clone());
                                to_be_removed.push(field_name.clone());
                                if let Some(value) = vals.get(&field_name) {
                                    delay_entry(&mut to_delay, xml_id, &field_name, value.clone());
                                }
                                if let Some(value) = vals.get(&model_field.name) {
                                    delay_entry(&mut to_delay, xml_id, &model_field.name, value.clone());
                                }
                            }
                        }
                    }
                }
            }
            // `for field_name in to_be_removed: del vals[field_name]`
            for field_name in &to_be_removed {
                if let Some(vals) = model_data.get_mut(xml_id).and_then(Value::as_object_mut) {
                    vals.shift_remove(field_name);
                }
            }
        }
        // `if any(to_delay.values()): all_data.append((model, to_delay))`
        if to_delay.values().any(|value| !value.is_empty()) {
            queue.push_back((model.clone(), to_delay));
        }
        // == the generator yielded (model, data): load the records ==
        let mut all_records_vals: Vec<Object> = Vec::new();
        for xml_id in &xml_ids {
            let mut record_vals =
                model_data.get(xml_id).and_then(Value::as_object).cloned().unwrap_or_default();
            // Extract the translations from the values
            let translation_keys: Vec<String> = record_vals
                .keys()
                .filter(|key| key.contains('@') || key.as_str() == "__translation_module__")
                .cloned()
                .collect();
            for key in &translation_keys {
                record_vals.shift_remove(key);
            }
            // _load_records matches own xml_ids, only a branch can fall back to
            // its root's
            let env_company = recs.env().company().await?;
            let mut branch_id: Option<i64> = None;
            if xml_id.parse::<i64>().is_err() && env_company.get("parent_id").await?.is_truthy() {
                // `(record := self.ref(xml_id, raise_if_not_found=False))`
                let record = ref_recs(recs, xml_id, false).await?;
                branch_id = record_ids(&record)?;
            }
            let xml_id_value = if let Some(id) = xml_id.parse::<i64>().ok().or(branch_id) {
                // `record_vals['id'] = xml_id; xml_id = False`
                record_vals.insert("id".into(), Value::Int(id));
                Value::Bool(false)
            } else {
                // `xml_id = self.company_xmlid(xml_id)`
                let mut kwargs = Object::new();
                let company_value = rec_ids_value(&env_company)?;
                if company_value.is_truthy() {
                    kwargs.insert("company".into(), company_value);
                }
                call_value(recs, "company_xmlid", &[v!(xml_id.as_str())], &kwargs).await?
            };
            // `'values': deref_values(record_vals, self.env[model])`
            Box::pin(deref_values(recs, &mut record_vals, &model, &mut ref_cache)).await?;
            all_records_vals.push(vals! {
                "xml_id": xml_id_value,
                "values": Value::Object(record_vals),
                "noupdate": v!(true),
            });
        }
        // `created_records[model] = self.with_context(lang='en_US')
        //  .env[model]._load_records(all_records_vals)`
        let model_recs = recs.env().try_model(&model)?.with_context(vals! {"lang": "en_US"});
        let created = model_recs._load_records(all_records_vals, false).await?;
        created_records.insert(model.clone(), rec_ids_value(&created)?);
        created_models.insert(model);
    }
    Ok(created_records)
}

// ---------------------------------------------------------------------------
// `deref_values` (chart_template.py:621-667).
// ---------------------------------------------------------------------------

/// Replace xml_id references by database ids in all provided values.
///
/// This allows to define all the data before the records even exist in the
/// database.
async fn deref_values(
    recs: &Records,
    values: &mut Object,
    model: &str,
    ref_cache: &mut RefCache,
) -> OdooResult<()> {
    let model_class = recs.env().try_model(model)?;
    // `fields = ((model._fields[k], k, v) for k, v in values.items() if k in model._fields)`
    let entries: Vec<(odoo_orm::fields::FieldDef, String, Value)> = values
        .iter()
        .filter_map(|(fname, value)| {
            model_class
                .class()
                .fields
                .get(fname)
                .map(|field| (field.clone(), fname.clone(), value.clone()))
        })
        .collect();
    let mut failed_fields: Vec<String> = Vec::new();
    for (field, fname, value) in entries {
        if !value.is_truthy() {
            // `values[fname] = False`
            values.insert(fname, Value::Bool(false));
        } else if value.as_str().is_some()
            && (field.ty == FieldType::Many2one
                || ((field.ty == FieldType::Integer || field.ty == FieldType::Many2oneReference)
                    && !is_digits(value.as_str().expect("checked above"))))
        {
            let s = value.as_str().expect("checked above");
            if s == "" || s == "False" || s == "None" {
                // `values[fname] = ref(value).id if value not in ('', 'False',
                // 'None') else False`
                values.insert(fname, Value::Bool(false));
                continue;
            }
            match ref_cached(recs, s, ref_cache).await {
                Ok(record) => {
                    values.insert(fname, super::id_or_false(&record)?);
                }
                // `except ValueError:` — the port catches every lookup error,
                // like Python catches the ValueError of env.ref (see the
                // status file)
                Err(_) => {
                    if model == "res.company" {
                        // Try a fallback on the company when reloading/loading
                        // on a branch
                        // `values[fname] = self.env.company[fname] or
                        //  self.env.company.root_id[fname] or False`
                        let env_company = recs.env().company().await?;
                        let company_value = super::field_or_false(&env_company, &fname).await?;
                        if company_value.is_truthy() {
                            values.insert(fname, company_value);
                        } else {
                            let root = env_company.recs("root_id").await?;
                            let root_value = super::field_or_false(&root, &fname).await?;
                            values.insert(
                                fname.clone(),
                                if root_value.is_truthy() { root_value } else { Value::Bool(false) },
                            );
                        }
                    } else {
                        super::logger().warning(format!(
                            "Failed when trying to recover {} for field={}",
                            s,
                            field.name,
                        ));
                        failed_fields.push(fname.clone());
                        values.insert(fname, Value::Bool(false));
                    }
                }
            }
        } else if is_x2many(&field)
            && value
                .as_slice()
                .and_then(|elements| elements.first())
                .map(|first| matches!(first, Value::Array(_) | Value::Tuple(_)))
                .unwrap_or(false)
        {
            // the value is a list of command triples (it is not empty: the
            // falsy case was handled above)
            let mut commands: Vec<Value> = value.as_slice().expect("checked above").to_vec();
            for element in &mut commands {
                let Some((command, id, last_part)) = command_parts(element) else {
                    continue;
                };
                // (0, 0, {'test': 'account.ref_name'}) -> Command.Create({'test': 13})
                if command == Command::Create.code() || command == Command::Update.code() {
                    let Some(last_values) = last_part.cloned() else {
                        continue;
                    };
                    let comodel = field.comodel().unwrap_or_default().to_string();
                    let mut last_values = last_values;
                    Box::pin(deref_values(recs, &mut last_values, &comodel, ref_cache)).await?;
                    set_command_part(element, Value::Object(last_values));
                }
                // (6, 0, ['account.ref_name']) -> Command.Set([13])
                else if command == Command::Set.code() {
                    let Some(subvalues) =
                        last_part.map(|values| values.values().cloned().collect::<Vec<Value>>())
                    else {
                        continue;
                    };
                    let mut new_values: Vec<Value> = Vec::with_capacity(subvalues.len());
                    for subvalue in subvalues {
                        if let Some(xml_id) = subvalue.as_str() {
                            let record = ref_cached(recs, xml_id, ref_cache).await?;
                            new_values.push(Value::Int(record.int_ids()?.first().copied().unwrap_or_default()));
                        } else {
                            new_values.push(subvalue);
                        }
                    }
                    set_command_part(element, Value::from_vec(new_values));
                }
                // `elif command == Command.LINK and isinstance(_id, str):`
                else if command == Command::Link.code() && id.as_str().is_some() {
                    let record = ref_cached(recs, id.as_str().expect("checked above"), ref_cache).await?;
                    let link_id = Value::Int(record.int_ids()?.first().copied().unwrap_or_default());
                    *element = Value::from_vec(vec![v!(4), link_id, v!(0)]); // Command.link(id)
                }
            }
            values.insert(fname, Value::from_vec(commands));
        } else if is_x2many(&field) && value.as_str().is_some() {
            // `values[fname] = [Command.set([ref(v).id for v in
            //  value.split(',') if v])]`
            let s = value.as_str().expect("checked above");
            let mut ids: Vec<Value> = Vec::new();
            for part in s.split(',') {
                if part.is_empty() {
                    continue;
                }
                let record = ref_cached(recs, part, ref_cache).await?;
                ids.push(Value::Int(record.int_ids()?.first().copied().unwrap_or_default()));
            }
            values.insert(
                fname,
                Value::from_vec(vec![Value::from_vec(vec![v!(6), v!(0), Value::from_vec(ids)])]),
            );
        }
    }
    // `for fname in failed_fields: del values[fname]`
    for fname in &failed_fields {
        values.shift_remove(fname);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `delay`'s `should_delay` (chart_template.py:672-690).
// ---------------------------------------------------------------------------

/// Defer writing some relations if the related records don't exist yet.
fn should_delay(
    env: &odoo_orm::environments::Environment,
    created_models: &HashSet<String>,
    yet_to_be_created_models: &[String],
    model: &str,
    field_name: &str,
    field_val: &Value,
    parent_models: &[String],
) -> bool {
    let mut parent_models = parent_models.to_vec();
    parent_models.push(model.to_string());
    let Ok(model_recs) = env.try_model(model) else {
        return false; // `self.env[model]._fields.get(field_name)` — no model, no field
    };
    let Some(field) = model_recs.class().fields.get(field_name) else {
        return false;
    };
    let comodel = field.comodel().unwrap_or_default().to_string();
    if !field.ty.is_relational()
        || created_models.contains(&comodel)
        // `isinstance(field_val, int)` — Python bools are ints
        || matches!(field_val, Value::Int(_) | Value::Bool(_))
    {
        return false;
    }
    let field_yet_to_be_created = parent_models.iter().any(|m| *m == comodel)
        || yet_to_be_created_models.iter().any(|m| *m == comodel);
    // `if not isinstance(field_val, list | tuple): return field_yet_to_be_created`
    let Some(elements) = field_val.as_slice() else {
        return field_yet_to_be_created;
    };
    // Check recursively if there are subfields that should be delayed
    for element in elements {
        match command_parts(element) {
            // `case Command.CREATE, _, dict() as values:` — recurse into the
            // values of the create command
            Some((command, _id, Some(values))) if command == Command::Create.code() => {
                for (subkey, subvalue) in values {
                    if should_delay(
                        env,
                        created_models,
                        yet_to_be_created_models,
                        &comodel,
                        subkey,
                        subvalue,
                        &parent_models,
                    ) {
                        return true;
                    }
                }
            }
            // `case int() as command, *_ if command in tuple(Command):`
            Some((command, _id, _)) if is_command_code(command) => {
                if field_yet_to_be_created {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// `field.type in ('one2many', 'many2many')`.
fn is_x2many(field: &odoo_orm::fields::FieldDef) -> bool {
    matches!(field.ty, FieldType::One2many | FieldType::Many2many)
}

/// `value.isdigit()` (chart_template.py:633): every character is a digit
/// (Rust `char::is_numeric`, slightly wider than Python `str.isdigit` — see
/// the status file); the empty string is not.
fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_numeric())
}

/// `vals[model_field.name]` — the `KeyError` of the Python source.
fn require_val<'a>(values: &'a Object, key: &str) -> OdooResult<&'a Value> {
    values.get(key).ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `self.ref(xmlid, raise_if_not_found)` — the direct method call, keeping
/// the recordset the method returns.
async fn ref_recs(recs: &Records, xml_id: &str, raise_if_not_found: bool) -> OdooResult<Records> {
    let ret = recs.call("ref", &[v!(xml_id), v!(raise_if_not_found)], &Object::new()).await?;
    super::ret_recs(ret, "ref")
}

/// The id of a `self.ref(...)` result (`record.id`); `None` when the recordset
/// is empty (the falsy `record` of the walrus).
fn record_ids(record: &Records) -> OdooResult<Option<i64>> {
    if record.is_empty() {
        return Ok(None);
    }
    Ok(Some(record.int_ids()?.first().copied().unwrap_or_default()))
}

/// The memoized `ref` (chart_template.py:619): the record of an xml_id, the
/// lookups cached for the whole `_load_data` run.
async fn ref_cached(recs: &Records, xml_id: &str, cache: &mut RefCache) -> OdooResult<Records> {
    if let Some(record) = cache.get(xml_id) {
        return Ok(record.clone());
    }
    let record = ref_raise(recs, xml_id).await?;
    cache.insert(xml_id.to_string(), record.clone());
    Ok(record)
}

/// `ref(xmlid)` with raise (the ValueError of a missing record is the
/// internal error of `env.ref_` in the port).
async fn ref_raise(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    let record = ref_recs(recs, xml_id, true).await?;
    if record.is_empty() {
        return Err(OdooError::internal(format!("ValueError: No record found for unique ID {xml_id:?}")));
    }
    Ok(record)
}

/// `to_delay[xml_id][field_name] = field_val` on the defaultdict.
fn delay_entry(to_delay: &mut Object, xml_id: &str, field_name: &str, value: Value) {
    let entry = to_delay
        .entry(xml_id.to_string())
        .or_insert_with(Value::object);
    if let Some(entry) = entry.as_object_mut() {
        entry.insert(field_name.to_string(), value);
    }
}

/// Replace the third element of a command triple in place.
fn set_command_part(element: &mut Value, new_part: Value) {
    if let Some(items) = element.as_array_mut() {
        if items.len() == 3 {
            items[2] = new_part;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `should_delay` (chart_template.py:672): a relational field whose
    /// comodel is yet to be created delays; an int id value never delays.
    #[test]
    fn test_should_delay() {
        let env_with_class = {
            let mut registry = odoo_orm::registry::Registry::init("test_db_delay", Vec::new());
            let mut move_class = odoo_orm::model_class::ModelClass::new(
                "account.move",
                odoo_orm::model_class::ModelMeta::new("account.move"),
            );
            move_class.fields.insert(
                "account_id".into(),
                odoo_orm::fields::FieldDef::many2one("account_id", "account.account"),
            );
            move_class
                .fields
                .insert("name".into(), odoo_orm::fields::FieldDef::char("name"));
            registry.set_model("account.move", std::sync::Arc::new(move_class));
            // the comodel the create-command recursion walks into
            let mut account_class = odoo_orm::model_class::ModelClass::new(
                "account.account",
                odoo_orm::model_class::ModelMeta::new("account.account"),
            );
            account_class
                .fields
                .insert("ref".into(), odoo_orm::fields::FieldDef::many2one("ref", "account.account"));
            registry.set_model("account.account", std::sync::Arc::new(account_class));
            odoo_orm::environments::Environment::null_cursor(std::sync::Arc::new(registry))
        };

        let created_models: HashSet<String> = HashSet::new();
        let yet_to_be_created = vec!["account.account".to_string()];

        // a m2o whose comodel is yet to be created: delay
        assert!(should_delay(
            &env_with_class,
            &created_models,
            &yet_to_be_created,
            "account.move",
            "account_id",
            &v!("account.ref_name"),
            &[],
        ));
        // an int id never delays
        assert!(!should_delay(
            &env_with_class,
            &created_models,
            &yet_to_be_created,
            "account.move",
            "account_id",
            &v!(42),
            &[],
        ));
        // a created comodel never delays
        let mut created = HashSet::new();
        created.insert("account.account".to_string());
        assert!(!should_delay(
            &env_with_class,
            &created,
            &yet_to_be_created,
            "account.move",
            "account_id",
            &v!("account.ref_name"),
            &[],
        ));
        // a non-relational field never delays
        assert!(!should_delay(
            &env_with_class,
            &created_models,
            &yet_to_be_created,
            "account.move",
            "name",
            &v!("whatever"),
            &[],
        ));
        // a link command delays when the comodel is yet to be created
        assert!(should_delay(
            &env_with_class,
            &created_models,
            &yet_to_be_created,
            "account.move",
            "account_id",
            &v!([v!([4, "account.ref_name", 0])]),
            &[],
        ));
        // a create command recursing into a delayed subfield of the comodel
        assert!(should_delay(
            &env_with_class,
            &created_models,
            &yet_to_be_created,
            "account.move",
            "account_id",
            &v!([v!([0, 0, vals! {"ref": v!("account.ref_name")}])]),
            &[],
        ));
    }

    /// `is_digits` is Python's `str.isdigit` for the ASCII digits and rejects
    /// the empty string.
    #[test]
    fn test_is_digits() {
        assert!(is_digits("123"));
        assert!(is_digits("0"));
        assert!(!is_digits(""));
        assert!(!is_digits("12a"));
        assert!(!is_digits("account.ref"));
    }

    /// `set_command_part` replaces the values of a command triple.
    #[test]
    fn test_set_command_part() {
        let mut command = v!([0, 0, vals! {"a": 1}]);
        set_command_part(&mut command, Value::Object(vals! {"a": 2}));
        assert_eq!(command, v!([0, 0, vals! {"a": 2}]));
        // a non-triple is left alone
        let mut not_a_command = v!([1, 2]);
        set_command_part(&mut not_a_command, Value::Object(vals! {"x": 1}));
        assert_eq!(not_a_command, v!([1, 2]));
    }
}
