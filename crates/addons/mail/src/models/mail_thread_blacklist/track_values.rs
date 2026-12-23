//! Port of the second half of `odoo/addons/mail/models/mail_track_mixin.py`
//! (unit mail-mdl-mail_thread_blacklist): the track value generation —
//! `_mail_track`, the field ordering, the value conversion, the
//! `mail.tracking.value` create-values builders and the tracking date/datetime
//! formatting. The model description and the storage methods live in the
//! sibling module [`super::track_mixin`].

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use odoo::prelude::*;
use odoo_orm::fields::{FieldDef, FieldType, TrackingSpec};
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{db_id, ids_of_value, or_value, record_key, ret_records, ret_value};

// ---------------------------------------------------------------------------
// Formatting helpers
// ---------------------------------------------------------------------------

/// `formatLang(self.env, value, rounding_unit=...)`
/// (mail_track_mixin.py:511, 512).
async fn format_lang_rec(recs: &Records, value: &Value, rounding_unit: &str) -> OdooResult<String> {
    odoo_orm::lang::format_lang(
        recs,
        value,
        2,
        true,
        None,
        None,
        odoo_tools::misc::RoundingMethod::HalfEven,
        rounding_unit,
    )
    .await
}

/// `format_amount(self.env, value, currency)` (mail_track_mixin.py:526, 527):
/// the port resolves the lang and the currency data itself (the Python helper
/// browses them from the environment).
async fn format_amount_rec(recs: &Records, value: &Value, currency: &Records) -> OdooResult<String> {
    let lang = odoo_orm::lang::get_lang(recs, None).await?;
    let info = odoo_tools::misc::CurrencyInfo {
        symbol: currency.get("symbol").await?.as_str().filter(|symbol| !symbol.is_empty()).map(str::to_string),
        position: currency.get("position").await?.to_string(),
        decimal_places: currency.get("decimal_places").await?.as_i64().unwrap_or(2) as i32,
    };
    odoo_tools::misc::format_amount(&lang, value.as_f64().unwrap_or(0.0), &info, true)
}

/// `fields.Datetime.to_string(datetime.combine(fields.Date.from_string(value),
/// datetime.min.time()))` (mail_track_mixin.py:538, 539), and `False` for a
/// falsy value.
fn tracking_datetime_of(value: &Value) -> OdooResult<Value> {
    if !value.is_truthy() {
        return Ok(Value::Bool(false));
    }
    let date: NaiveDate = match value {
        Value::Date(date) => *date,
        other => odoo::value::parse_date(&other.to_string())
            .ok_or_else(|| OdooError::internal(format!("Invalid date value {other}")))?,
    };
    Ok(Value::from(
        NaiveDateTime::new(date, NaiveTime::MIN).format("%Y-%m-%d %H:%M:%S").to_string(),
    ))
}

/// `dict(col_info['selection']).get(key, key)` (mail_track_mixin.py:552, 554):
/// the label of a selection value, the raw value as fallback (Python builds
/// the dict from the pairs, so a duplicated value keeps the last label).
fn selection_get(selection: &Value, key: &Value) -> OdooResult<Value> {
    let mut found: Option<Value> = None;
    for item in selection.as_slice().unwrap_or_default() {
        let pair = item.as_slice().unwrap_or_default();
        if pair.len() == 2 && pair[0].py_eq(key) {
            found = Some(pair[1].clone());
        }
    }
    Ok(found.unwrap_or_else(|| key.clone()))
}

/// `dict(col_info['selection'])[key]` (mail_track_mixin.py:553, 555): the
/// label of a selection value; a missing key is a `KeyError` in Python.
fn selection_index(selection: &Value, key: &Value) -> OdooResult<Value> {
    let mut found: Option<Value> = None;
    for item in selection.as_slice().unwrap_or_default() {
        let pair = item.as_slice().unwrap_or_default();
        if pair.len() == 2 && pair[0].py_eq(key) {
            found = Some(pair[1].clone());
        }
    }
    found.ok_or_else(|| OdooError::internal(format!("KeyError: {}", key.py_repr())))
}

/// The `(id, display name)` pair `_create_mail_tracking_values` reduces a
/// many2one value to (mail_track_mixin.py:562-570): a falsy value becomes
/// `(0, '')`; a `(id, display name)` pair from a properties field is kept; a
/// recordset — which travels through the dynamic call as its ids — is browsed
/// on the comodel (`col_info['relation']`) to read the display name.
async fn many2one_pair(recs: &Records, value: &Value, relation: Option<&str>) -> OdooResult<(Value, Value)> {
    if !value.is_truthy() {
        return Ok((Value::Int(0), v!("")));
    }
    if let Some(items) = value.as_slice() {
        let is_id_list = items.iter().all(|item| matches!(item, Value::Int(_)));
        if !is_id_list && items.len() == 2 {
            return Ok((items[0].clone(), items[1].clone()));
        }
    }
    let Some(relation) = relation else {
        return Err(OdooError::internal("the col_info of a tracked many2one has no relation"));
    };
    let record = recs.model(relation).browse(ids_of_value(value));
    let id = super::id_or_false(&record)?;
    let display_name = if record.is_empty() { Value::Bool(false) } else { record.get("display_name").await? };
    Ok((id, display_name))
}

/// The comma-joined display names `_create_mail_tracking_values` builds for
/// the `{one2many, many2many, tags}` types (mail_track_mixin.py:586-609): a
/// falsy value gives `''`; a recordset (ids in the port) gives the display
/// names with the `Unnamed` fallback; a `[(id, display name), ...]` list from
/// a properties field keeps the second elements.
async fn x2many_char(recs: &Records, value: &Value, relation: &str, model_name: &str) -> OdooResult<String> {
    if !value.is_truthy() {
        return Ok(String::new());
    }
    if let Some(items) = value.as_slice() {
        let is_pair_list = items
            .iter()
            .all(|item| matches!(item, Value::Array(_) | Value::Tuple(_)) && item.len() == Some(2));
        if is_pair_list {
            return Ok(items
                .iter()
                .map(|item| item.idx(1).map(Value::to_string).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(", "));
        }
    }
    let records = recs.model(relation).browse(ids_of_value(value));
    let mut names = Vec::with_capacity(records.len());
    for record in records.iter() {
        let display_name = record.get("display_name").await?;
        let name = if display_name.is_truthy() {
            display_name.to_string()
        } else {
            // Python: `self.env._('Unnamed %(record_model_name)s (%(record_id)s)',
            //          record_model_name=model_name, record_id=value.id)`
            format!("Unnamed {} ({})", model_name, db_id(&record.id()?)?)
        };
        names.push(name);
    }
    Ok(names.join(", "))
}

/// Python `getattr(self._fields[fname], 'tracking', True)` of
/// `_mail_track_get_field_sequence` (mail_track_mixin.py:445): an absent
/// attribute reads `True`, an explicit `tracking=False` reads `False`.
fn tracking_value_of(field: &FieldDef) -> Value {
    match &field.tracking {
        Some(TrackingSpec::Sequence(sequence)) => Value::Int(*sequence),
        Some(TrackingSpec::Tracked) => Value::Bool(true),
        Some(TrackingSpec::Off) => Value::Bool(false),
        None => Value::Bool(true),
    }
}

// ---------------------------------------------------------------------------
// The methods
// ---------------------------------------------------------------------------

method! {
    /// `_mail_track(self, tracked_fields_get, initial_values)` (mail_track_mixin.py:349):
    /// for a given record, fields to check (tuple column name, column info)
    /// and initial values, return a valid command to create tracking values.
    /// The method accepts a single record or an empty one (where all field
    /// values will be falsy).
    ///
    /// :param dict[str, ValuesType] tracked_fields_get: fields_get of updated
    ///     fields on which tracking is checked and performed;
    /// :param ValuesType initial_values: dict of initial values for each
    ///     updated fields;
    ///
    /// :return: a tuple (changes, tracking_values) where
    ///   changes: set of updated column names; contains onchange tracked
    ///   fields that changed;
    ///   tracking_values: a values to create ``mail.tracking.value`` records;
    pub async fn _mail_track(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tracked_fields_get: Value = p.get("tracked_fields_get", Value::Null)?;
        let initial_values_value: Value = p.get("initial_values", Value::Null)?;
        p.done()?;
        if recs.len() > 1 {
            return Err(OdooError::internal(format!("Expected empty or single record: {recs}")));
        }
        // Python: `end_values = self.env.cr.precommit.data.get(
        //          f'mail.tracking.end_values.{self._name}', {})`
        let end_values: Object = recs
            .env()
            .cr()
            .precommit
            .data_get(&format!("mail.tracking.end_values.{}", recs.model_name()))
            .and_then(|value| Object::from_value(&value).ok())
            .unwrap_or_default();
        let initial_values = Object::from_value(&initial_values_value)?;
        // Python: `updated = set()` — the port keeps the visited order
        let mut updated: Vec<String> = Vec::new();
        let mut tracking_values: Vec<Value> = Vec::new();
        // Python: `self.id` — False on an empty recordset (no end values then)
        let record_key_str = recs.id().ok().map(|id| record_key(&id));
        let end_for_record: Option<Object> = match &record_key_str {
            Some(key) => end_values.get(key).and_then(|value| if value.is_null() { None } else { Object::from_value(value).ok() }),
            None => None,
        };

        for item in ret_value(
            recs.call("_mail_track_order_fields", &[tracked_fields_get.clone()], &Object::new()).await?,
            "mail.track.mixin._mail_track_order_fields",
        )?
        .as_slice()
        .unwrap_or_default()
        .iter()
        {
            let (col_name, fields_get_info) = match item.as_slice() {
                Some(pair) if pair.len() == 2 => (pair[0].to_string(), pair[1].clone()),
                _ => {
                    return Err(OdooError::internal(
                        "_mail_track_order_fields did not return (name, info) pairs",
                    ))
                }
            };
            // Python: `if col_name not in initial_values: continue`
            let Some(initial_value) = initial_values.get(&col_name).cloned() else {
                continue;
            };
            let field = recs.class().field(&col_name);
            let field_exists = field.is_some();
            // Python: `if col_name in end_values.get(self.id, {}): ... elif
            //          col_name in self: ... else: raise ValueError(...)`
            let end_value = end_for_record.as_ref().and_then(|dict| dict.get(&col_name).cloned());
            let new_value = if let Some(end_value) = end_value {
                end_value
            } else if field_exists {
                // Python: `self._track_convert_value(col_name, self[col_name])` —
                // an empty recordset reads every field as falsy
                let col_value = if recs.is_empty() { Value::Bool(false) } else { recs.get(&col_name).await? };
                ret_value(
                    recs.call("_track_convert_value", &[v!(col_name.clone()), col_value], &Object::new()).await?,
                    "mail.track.mixin._track_convert_value",
                )?
            } else {
                return Err(OdooError::internal(format!("Impossible to find end value when tracking {col_name}")));
            };
            // Python: `if new_value == initial_value or (not new_value and not initial_value): continue`
            if new_value.py_eq(&initial_value) || (!new_value.is_truthy() && !initial_value.is_truthy()) {
                continue;
            }

            if field.is_some_and(|field| field.ty == FieldType::Properties) {
                updated.push(col_name.clone());
                let field = field.expect("checked above");
                // Python: `properties = {p['name']: p.get('value') for p in
                //          self._fields[col_name].convert_to_read(self[col_name], self)}`
                let col_value = if recs.is_empty() { Value::Bool(false) } else { recs.get(&col_name).await? };
                let read_value = field.convert_to_read(&col_value, recs, true).await?;
                let mut properties = Object::new();
                for property in read_value.as_slice().unwrap_or_default() {
                    let name = property
                        .get("name")
                        .ok_or_else(|| OdooError::internal("KeyError: 'name'"))?
                        .to_string();
                    let value = property.get("value").cloned().unwrap_or(Value::Null);
                    properties.insert(name, value);
                }
                // Python: `for property_ in initial_value[::-1] if ...` — the
                // properties are shown in the same order as in the definition
                for property in initial_value.as_slice().unwrap_or_default().iter().rev() {
                    let prop_type = property
                        .get("type")
                        .ok_or_else(|| OdooError::internal("KeyError: 'type'"))?
                        .to_string();
                    if matches!(prop_type.as_str(), "separator" | "html" | "signature" | "many2many" | "tags") {
                        continue;
                    }
                    // Python: `property_.get('value') != properties.get(property_.get('name'))`
                    let prop_value = property.get("value").cloned().unwrap_or(Value::Null);
                    let other = match property.get("name") {
                        Some(name) => properties.get(&name.to_string()).cloned().unwrap_or(Value::Null),
                        None => Value::Null,
                    };
                    if prop_value.py_eq(&other) {
                        continue;
                    }
                    // Python: `property_.get('tracking')`
                    if !property.get("tracking").is_some_and(Value::is_truthy) {
                        continue;
                    }
                    tracking_values.push(ret_value(
                        recs
                            .call(
                                "_create_mail_tracking_values_property",
                                &[property.clone(), v!(col_name.clone()), fields_get_info.clone()],
                                &Object::new(),
                            )
                            .await?,
                        "mail.track.mixin._create_mail_tracking_values_property",
                    )?);
                }
                continue;
            }

            updated.push(col_name.clone());
            tracking_values.push(ret_value(
                recs
                    .call(
                        "_create_mail_tracking_values",
                        &[initial_value.clone(), new_value, v!(col_name.clone()), fields_get_info],
                        &Object::new(),
                    )
                    .await?,
                "mail.track.mixin._create_mail_tracking_values",
            )?);
        }

        // Python: `return updated, tracking_values` — a set travels as a list
        Ok(Ret::Value(v!([
            Value::from_vec(updated.into_iter().map(|name| v!(name)).collect::<Vec<_>>()),
            Value::from_vec(tracking_values),
        ])))
    }
}

/// The sort key of `_mail_track_order_fields` (mail_track_mixin.py:421-425):
/// the tracking sequence (fields_get data, default 100), the properties flag
/// (properties after regular fields), then the name.
fn order_key<'a>(name: &'a str, info: &Value) -> (i64, bool, &'a str) {
    (
        info.get("tracking_sequence").and_then(Value::as_i64).unwrap_or(100),
        info.get("type").is_some_and(|type_| type_.as_str() == Some("properties")),
        name,
    )
}

method! {
    /// `_mail_track_order_fields(self, tracked_fields_get)` (mail_track_mixin.py:409):
    /// order tracking, based on sequence found on field definition. When
    /// having several identical sequences, properties are added after, and
    /// then field name is used.
    ///
    /// The port returns the ordered pairs as `[name, info]` items (Python
    /// returns the `dict.items()` tuples).
    pub async fn _mail_track_order_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tracked_fields_get: Value = p.get("tracked_fields_get", Value::Null)?;
        p.done()?;
        let _ = recs;
        let tracked_fields_get = Object::from_value(&tracked_fields_get)?;
        let mut fields_track_info: Vec<(String, Value)> =
            tracked_fields_get.into_iter().map(|(name, info)| (name, info)).collect();
        // sorting: sequence ASC, name ASC (higher sequence -> displayed last,
        // then order by name). Model order being id DESC (aka: first insert ->
        // last displayed) insert should be done by descending sequence then
        // descending name.
        fields_track_info.sort_by(|(a_name, a_info), (b_name, b_info)| {
            order_key(b_name, b_info).cmp(&order_key(a_name, a_info))
        });
        Ok(Ret::Value(Value::from_vec(
            fields_track_info.into_iter().map(|(name, info)| v!([name, info])).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_track_convert_value(self, fname, value)` (mail_track_mixin.py:428).
    pub async fn _track_convert_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        if recs.len() > 1 {
            return Err(OdooError::internal(format!("Expected empty or single record: {recs}")));
        }
        // Python: `if fname in self and (field := self._fields[fname]).type == 'properties'`
        if let Some(field) = recs.class().field(&fname) {
            if field.ty == FieldType::Properties {
                // get the properties definition with the value (not just the
                // dict with the value)
                return Ok(Ret::Value(field.convert_to_read(&value, recs, true).await?));
            }
        }
        Ok(Ret::Value(value))
    }
}

method! {
    /// `_mail_track_get_field_sequence(self, fname)` (mail_track_mixin.py:437):
    /// find tracking sequence of a given field, given their name. Current
    /// parameter 'tracking' should be an integer, but attributes with True
    /// are still supported.
    pub async fn _mail_track_get_field_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        p.done()?;
        // Python: `if fname not in self._fields: return 100`
        let Some(field) = recs.class().field(&fname) else {
            return Ok(Ret::Value(v!(100)));
        };
        let mut sequence = tracking_value_of(field);
        if field.ty == FieldType::Properties && sequence == v!(true) {
            // default properties sequence is after the definition record
            let definition_record = odoo_orm::fields_properties::definition_record(field)
                .ok_or_else(|| OdooError::internal(format!("field {fname} has no definition_record")))?;
            let definition_field = recs.class().field(definition_record).ok_or_else(|| {
                OdooError::internal(format!("Invalid field {definition_record:?} on model {:?}", recs.model_name()))
            })?;
            sequence = tracking_value_of(definition_field);
        }
        // Python: `return 100 if sequence is True else sequence`
        Ok(Ret::Value(if sequence == v!(true) { v!(100) } else { sequence }))
    }
}

method! {
    /// `_create_mail_tracking_values(self, initial_value, new_value, col_name, col_info)`
    /// (mail_track_mixin.py:456): prepare values to create a
    /// mail.tracking.value. It prepares old and new value according to the
    /// field type. Note that tracking may not match existing fields as we may
    /// track custom values for logging purpose.
    ///
    /// :param Any initial_value: field value before the change. Relational
    ///     fields should contain RecordSets;
    /// :param Any new_value: field value after the change. Relational fields
    ///     should contain RecordSets;
    /// :param str col_name: technical field name, column name (e.g. 'user_id);
    /// :param ValuesType col_info: result of fields_get(col_name);
    ///
    /// :return: a dict of values valid for `mail.tracking.value` creation;
    pub async fn _create_mail_tracking_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let initial_value: Value = p.get("initial_value", Value::Null)?;
        let new_value: Value = p.get("new_value", Value::Null)?;
        let col_name: String = p.get("col_name", String::new())?;
        let col_info_value: Value = p.get("col_info", Value::Null)?;
        p.done()?;
        let col_info = Object::from_value(&col_info_value)?;

        // Python: `if field_id := col_info.get('field_id'): field =
        //          self.env['ir.model.fields'].sudo().browse(field_id)
        //          else: field = self.env['ir.model.fields']._get(self._name, col_name)`
        let ir_model_fields = recs.model("ir.model.fields");
        let field = match col_info.get("field_id").filter(|value| value.is_truthy()) {
            Some(field_id) => ir_model_fields.sudo(true).browse(ids_of_value(field_id)),
            None => ret_records(
                ir_model_fields
                    .call("_get", &[v!(recs.model_name()), v!(col_name.clone())], &Object::new())
                    .await?,
                &ir_model_fields,
                "ir.model.fields._get",
            )?,
        };
        let mut field_info = Object::new();
        // field information (to be popped, kept for post processing)
        let col_type = col_info
            .get("type")
            .ok_or_else(|| OdooError::internal("KeyError: 'type'"))?
            .to_string();
        let field_id_value = if field.is_empty() { Value::Bool(false) } else { super::id_or_false(&field)? };
        let field_description =
            if field.is_empty() { Value::Bool(false) } else { field.get("field_description").await? };
        let mut values = vals! {
            "field_id": field_id_value,
            "field_name": v!(col_name.clone()),
            "field_label": if col_info.contains_key("string") {
                col_info.get("string").cloned().unwrap_or(Value::Bool(false))
            } else {
                field_description
            },
            "field_type": v!(col_type.clone()),
            "old_value": initial_value.clone(),
            "new_value": new_value.clone(),
        };
        // when no field linked to tracking, store data in field_info, like
        // when the field is removed
        if field.is_empty() {
            field_info.insert(
                "desc".to_string(),
                col_info.get("string").cloned().ok_or_else(|| OdooError::internal("KeyError: 'string'"))?,
            );
            field_info.insert("name".to_string(), v!(col_name.clone()));
            field_info.insert("type".to_string(), v!(col_type.clone()));
        }
        // store company information for company dependent fields
        if matches!(col_info.get("company_dependent"), Some(Value::Bool(true))) {
            let company = recs.env().company().await?;
            field_info.insert("company_id".to_string(), super::id_or_false(&company)?);
            values.insert("company_name".to_string(), company.get("name").await?);
        }

        match col_type.as_str() {
            "integer" | "float" | "char" | "text" => {
                values.insert(format!("old_value_{col_type}"), initial_value.clone());
                values.insert(format!("new_value_{col_type}"), new_value.clone());
                if col_type == "char" || col_type == "text" {
                    values.insert("old_value".to_string(), or_value(&initial_value, v!("None")));
                    values.insert("new_value".to_string(), or_value(&new_value, v!("None")));
                } else {
                    // float, integer
                    let rounding_unit = if col_type == "integer" { "units" } else { "decimals" };
                    values.insert(
                        "old_value".to_string(),
                        Value::from(format_lang_rec(recs, &or_value(&initial_value, v!(0)), rounding_unit).await?),
                    );
                    values.insert(
                        "new_value".to_string(),
                        Value::from(format_lang_rec(recs, &or_value(&new_value, v!(0)), rounding_unit).await?),
                    );
                }
            }
            "monetary" => {
                // Python: `currency_id = col_info.get('currency_id')` — falls
                // back on the currency field of the record
                let currency_id_from_col_info = col_info.get("currency_id").cloned().unwrap_or(Value::Bool(false));
                let (currency, currency_id) = if currency_id_from_col_info.is_truthy() {
                    let currency = recs.model("res.currency").browse(ids_of_value(&currency_id_from_col_info));
                    (currency, currency_id_from_col_info)
                } else {
                    let currency_field = col_info
                        .get("currency_field")
                        .ok_or_else(|| OdooError::internal("KeyError: 'currency_field'"))?
                        .to_string();
                    let currency = recs.recs(&currency_field).await?;
                    let currency_id = super::id_or_false(&currency)?;
                    (currency, currency_id)
                };
                field_info.insert("currency_id".to_string(), currency_id);
                values.insert("old_value_float".to_string(), initial_value.clone());
                values.insert("new_value_float".to_string(), new_value.clone());
                values.insert(
                    "old_value".to_string(),
                    if currency.is_empty() {
                        Value::from(format_lang_rec(recs, &or_value(&initial_value, v!(0)), "decimals").await?)
                    } else {
                        Value::from(format_amount_rec(recs, &or_value(&initial_value, v!(0)), &currency).await?)
                    },
                );
                values.insert(
                    "new_value".to_string(),
                    if currency.is_empty() {
                        Value::from(format_lang_rec(recs, &or_value(&new_value, v!(0)), "decimals").await?)
                    } else {
                        Value::from(format_amount_rec(recs, &or_value(&new_value, v!(0)), &currency).await?)
                    },
                );
            }
            "datetime" => {
                values.insert("old_value_datetime".to_string(), initial_value.clone());
                values.insert("new_value_datetime".to_string(), new_value.clone());
                values.insert(
                    "old_value".to_string(),
                    if initial_value.is_truthy() {
                        ret_value(
                            recs.call("_format_tracking_datetime", &[initial_value.clone()], &Object::new()).await?,
                            "mail.track.mixin._format_tracking_datetime",
                        )?
                    } else {
                        v!("None")
                    },
                );
                values.insert(
                    "new_value".to_string(),
                    if new_value.is_truthy() {
                        ret_value(
                            recs.call("_format_tracking_datetime", &[new_value.clone()], &Object::new()).await?,
                            "mail.track.mixin._format_tracking_datetime",
                        )?
                    } else {
                        v!("None")
                    },
                );
            }
            "date" => {
                values.insert("old_value_datetime".to_string(), tracking_datetime_of(&initial_value)?);
                values.insert("new_value_datetime".to_string(), tracking_datetime_of(&new_value)?);
                values.insert(
                    "old_value".to_string(),
                    if initial_value.is_truthy() {
                        ret_value(
                            recs.call("_format_tracking_date", &[initial_value.clone()], &Object::new()).await?,
                            "mail.track.mixin._format_tracking_date",
                        )?
                    } else {
                        v!("None")
                    },
                );
                values.insert(
                    "new_value".to_string(),
                    if new_value.is_truthy() {
                        ret_value(
                            recs.call("_format_tracking_date", &[new_value.clone()], &Object::new()).await?,
                            "mail.track.mixin._format_tracking_date",
                        )?
                    } else {
                        v!("None")
                    },
                );
            }
            "boolean" => {
                values.insert("old_value_integer".to_string(), initial_value.clone());
                values.insert("new_value_integer".to_string(), new_value.clone());
                values.insert(
                    "old_value".to_string(),
                    if initial_value.is_truthy() { v!("Yes") } else { v!("No") },
                );
                values.insert("new_value".to_string(), if new_value.is_truthy() { v!("Yes") } else { v!("No") });
            }
            "selection" => {
                let selection = col_info
                    .get("selection")
                    .ok_or_else(|| OdooError::internal("KeyError: 'selection'"))?
                    .clone();
                // Python: `initial_value and dict(col_info['selection']).get(initial_value, initial_value) or 'None'`
                let old_label =
                    if initial_value.is_truthy() { selection_get(&selection, &initial_value)? } else { Value::Bool(false) };
                // Python: `new_value and dict(col_info['selection'])[new_value] or 'None'`
                let new_label = if new_value.is_truthy() { selection_index(&selection, &new_value)? } else { Value::Bool(false) };
                values.insert("old_value".to_string(), or_value(&old_label, v!("None")));
                values.insert("new_value".to_string(), or_value(&new_label, v!("None")));
                values.insert("old_value_char".to_string(), or_value(&old_label, v!("")));
                values.insert("new_value_char".to_string(), or_value(&new_label, v!("")));
            }
            "many2one" => {
                // Can be:
                // - False value
                // - recordset, in case of standard field (the port receives
                //   its ids and browses the comodel)
                // - (id, display name), in case of properties (read format)
                let relation = col_info.get("relation").map(|value| value.to_string());
                let (old_id, old_name) = many2one_pair(recs, &initial_value, relation.as_deref()).await?;
                let (new_id, new_name) = many2one_pair(recs, &new_value, relation.as_deref()).await?;
                values.insert("old_value".to_string(), or_value(&old_name, v!("None")));
                values.insert("new_value".to_string(), or_value(&new_name, v!("None")));
                values.insert("old_value_integer".to_string(), old_id);
                values.insert("new_value_integer".to_string(), new_id);
                values.insert("old_value_char".to_string(), old_name);
                values.insert("new_value_char".to_string(), new_name);
            }
            "one2many" | "many2many" | "tags" => {
                // Can be:
                // - False value
                // - recordset, in case of standard field (the port receives
                //   its ids and browses the comodel)
                // - [(id, display name), ...], in case of properties (read format)
                let relation_value =
                    if field.is_empty() { Value::Bool(false) } else { field.get("relation").await? };
                let model_record = ret_records(
                    recs.model("ir.model").call("_get", &[relation_value], &Object::new()).await?,
                    &recs.model("ir.model"),
                    "ir.model._get",
                )?;
                let model_name = model_record.get("display_name").await?.to_string();
                let relation = field.get("relation").await?.to_string();
                let old_value_char = Value::from(x2many_char(recs, &initial_value, &relation, &model_name).await?);
                let new_value_char = Value::from(x2many_char(recs, &new_value, &relation, &model_name).await?);
                values.insert("old_value".to_string(), or_value(&old_value_char, v!("None")));
                values.insert("new_value".to_string(), or_value(&new_value_char, v!("None")));
                values.insert("old_value_char".to_string(), old_value_char);
                values.insert("new_value_char".to_string(), new_value_char);
            }
            _ => {
                // the Python message keeps its (unbalanced) parenthesis
                let field_name =
                    if field.is_empty() { Value::Bool(false).to_string() } else { field.get("name").await?.to_string() };
                return Err(OdooError::internal(format!(
                    "Unsupported tracking on field {field_name} (type {col_type}"
                )));
            }
        }

        // do not store '{}' if void, just keep void
        if !field_info.is_empty() {
            values.insert("field_info".to_string(), Value::Object(field_info));
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_format_tracking_date(self, value)` (mail_track_mixin.py:625): format
    /// a tracked date with locale formatting.
    //
    // TODO(port): the body needs `babel.dates.get_date_format` — the CLDR
    // date patterns are not embedded in the port's locale stand-in
    // (`odoo_tools::misc::Locale` only carries the short patterns).
    pub async fn _format_tracking_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let lang = recs.env().lang().await?;
        let _locale = odoo_tools::misc::babel_locale_parse(lang.as_deref());
        todo!("TODO(port): mail_track_mixin.py:627 uses babel.dates.get_date_format (CLDR date patterns, not ported)")
    }
}

method! {
    /// `_format_tracking_datetime(self, value)` (mail_track_mixin.py:631):
    /// format a tracked datetime with locale formatting and timezone.
    //
    // TODO(port): the body needs `babel.dates.get_datetime_format` /
    // `get_time_format` — the CLDR patterns are not embedded in the port's
    // locale stand-in.
    pub async fn _format_tracking_datetime(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let lang = recs.env().lang().await?;
        let _locale = odoo_tools::misc::babel_locale_parse(lang.as_deref());
        todo!("TODO(port): mail_track_mixin.py:636 uses babel.dates.get_datetime_format/get_time_format (CLDR patterns, not ported)")
    }
}

method! {
    /// `_create_mail_tracking_values_property(self, initial_value, col_name, col_info)`
    /// (mail_track_mixin.py:642): like '_create_mail_tracking_values' but for
    /// a given property of a property field.
    pub async fn _create_mail_tracking_values_property(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let initial_value: Value = p.get("initial_value", Value::Null)?;
        let col_name: String = p.get("col_name", String::new())?;
        let col_info_value: Value = p.get("col_info", Value::Null)?;
        p.done()?;
        let mut col_info = Object::from_value(&col_info_value)?;
        let prop_type = initial_value
            .get("type")
            .ok_or_else(|| OdooError::internal("KeyError: 'type'"))?
            .to_string();
        // Python: `col_info = col_info | {'type': ..., 'selection': initial_value.get('selection')}`
        col_info.insert("type".to_string(), v!(prop_type.clone()));
        col_info.insert("selection".to_string(), initial_value.get("selection").cloned().unwrap_or(Value::Null));
        if prop_type == "monetary" && !col_info.contains_key("currency_field") {
            col_info.insert(
                "currency_field".to_string(),
                initial_value.get("currency_field").cloned().unwrap_or(Value::Null),
            );
        }
        // custom label / description for property field
        let string_of = |object: &Object| -> OdooResult<String> {
            Ok(object
                .get("string")
                .ok_or_else(|| OdooError::internal("KeyError: 'string'"))?
                .to_string())
        };
        let field_label = format!("{}: {}", string_of(&col_info)?, string_of(&Object::from_value(&initial_value)?)?);

        // Python: `value = initial_value.get('value', False)`
        let mut value = initial_value.get("value").cloned().unwrap_or(v!(false));
        if value.is_truthy() && prop_type == "tags" {
            // Python: `value = [t for t in initial_value.get('tags', []) if t[0] in value]`
            let tags = initial_value.get("tags").cloned().unwrap_or(v!([]));
            let selected: Vec<Value> = tags
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter(|tag| {
                    let first = tag.idx(0).cloned().unwrap_or(Value::Null);
                    value.as_slice().is_some_and(|items| items.iter().any(|item| item.py_eq(&first)))
                })
                .cloned()
                .collect();
            value = Value::from_vec(selected);
        }

        // Python: `self[col_name].get(initial_value.get('name'))` — the
        // property dict of the current value with that name (None when absent)
        let col_value = if recs.is_empty() { Value::Bool(false) } else { recs.get(&col_name).await? };
        let new_value = (|| {
            let name = initial_value.get("name")?;
            col_value
                .as_slice()?
                .iter()
                .find(|property| property.get("name").is_some_and(|property_name| property_name.py_eq(name)))
                .cloned()
        })()
        .unwrap_or(Value::Null);

        let tracking_values = ret_value(
            recs
                .call(
                    "_create_mail_tracking_values",
                    &[value, new_value, v!(col_name.clone()), Value::Object(col_info.clone())],
                    &Object::new(),
                )
                .await?,
            "mail.track.mixin._create_mail_tracking_values",
        )?;
        let mut tracking_values = Object::from_value(&tracking_values)?;
        // Python: `field_info = {**(tracking_values.get('field_info') or {}), ...}`
        let mut field_info = match tracking_values.get("field_info").filter(|value| !value.is_null()) {
            Some(value) => Object::from_value(value)?,
            None => Object::new(),
        };
        field_info.insert("desc".to_string(), v!(field_label.clone()));
        field_info.insert("name".to_string(), v!(col_name.clone()));
        field_info.insert("type".to_string(), v!(prop_type));
        tracking_values.insert("field_info".to_string(), Value::Object(field_info));
        tracking_values.insert("field_label".to_string(), v!(field_label));
        Ok(Ret::Value(Value::Object(tracking_values)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// The `MethodFn` of a registered method of the track mixin.
    fn mixin_fn(name: &str) -> odoo_orm::method::MethodFn {
        super::super::track_mixin::MailTrackMixin
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    fn empty_chain() -> Arc<odoo_orm::model_class::MethodChain> {
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()))
    }

    /// The (sequence, is_properties, name) order of `_mail_track_order_fields`:
    /// descending sequence, then properties after regular fields, then
    /// descending name (mail_track_mixin.py:421-425).
    #[tokio::test]
    async fn test_mail_track_order_fields_sorts_by_sequence_then_type_then_name() {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("mail_track_values_test", Vec::new());
        let class = ModelClass::new("mail.track.mixin", super::super::track_mixin::MailTrackMixin.meta());
        registry.set_model("mail.track.mixin", Arc::new(class));
        let recs = Environment::null_cursor(Arc::new(registry)).model("mail.track.mixin");

        let tracked_fields_get = vals! {
            // sequence 30, a char field
            "alpha": v!({"type": "char", "tracking_sequence": 30}),
            // sequence 10, a properties field (properties sort after regular fields)
            "beta": v!({"type": "properties", "tracking_sequence": 10}),
            // sequence 30 again, name after alpha
            "gamma": v!({"type": "text", "tracking_sequence": 30}),
            // no tracking_sequence: the default 100
            "delta": v!({"type": "integer"}),
        };
        let order = mixin_fn("_mail_track_order_fields");
        let ret = order(
            &recs,
            &[Value::Object(tracked_fields_get)],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(empty_chain(), 0),
        )
        .await
        .unwrap();
        let ordered = ret_value(ret, "_mail_track_order_fields").unwrap();
        let names: Vec<String> = ordered
            .as_slice()
            .unwrap()
            .iter()
            .map(|item| item.idx(0).unwrap().to_string())
            .collect();
        // descending sequence (100, 30, 30, 10); equal sequences keep the
        // descending name (gamma before alpha); properties stay among the
        // same-sequence fields
        assert_eq!(names, vec!["delta", "gamma", "alpha", "beta"]);
    }

    #[tokio::test]
    async fn test_mail_track_get_field_sequence_defaults() {
        use odoo_orm::environments::Environment;
        use odoo_orm::fields::FieldDef;
        use odoo_orm::model_class::ModelClass;
        use odoo_orm::registry::Registry;

        let mut registry = Registry::init("mail_track_values_test_seq", Vec::new());
        let mut class = ModelClass::new("mail.track.mixin", super::super::track_mixin::MailTrackMixin.meta());
        let mut put = |field: FieldDef| {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("mail.track.mixin", &name);
            class.fields.insert(name, field);
        };
        put(FieldDef::char("tracked_low").tracking(3));
        put(FieldDef::char("tracked_default").tracking(true));
        put(FieldDef::char("untracked"));
        registry.set_model("mail.track.mixin", Arc::new(class));
        let recs = Environment::null_cursor(Arc::new(registry)).model("mail.track.mixin");

        let sequence = mixin_fn("_mail_track_get_field_sequence");
        async fn run(
            f: odoo_orm::method::MethodFn,
            recs: &Records,
            fname: &str,
        ) -> Value {
            ret_value(
                f(recs, &[v!(fname)], &Object::new(), &mut odoo_orm::method::MethodCtx::new(empty_chain(), 0))
                    .await
                    .unwrap(),
                "_mail_track_get_field_sequence",
            )
            .unwrap()
        }
        // tracking=3 → 3; tracking=True → 100 (Python: `100 if sequence is True else sequence`)
        assert_eq!(run(sequence, &recs, "tracked_low").await, v!(3));
        assert_eq!(run(sequence, &recs, "tracked_default").await, v!(100));
        // an untracked field has no tracking attribute: `getattr(.., True)`
        // reads True → 100
        assert_eq!(run(sequence, &recs, "untracked").await, v!(100));
        // an unknown field: `if fname not in self._fields: return 100`
        assert_eq!(run(sequence, &recs, "missing").await, v!(100));
    }

    #[test]
    fn test_tracking_datetime_of_matches_python_to_string() {
        // `fields.Datetime.to_string(datetime.combine(date, datetime.min.time()))`
        let date = chrono::NaiveDate::from_ymd_opt(2025, 11, 21).unwrap();
        assert_eq!(tracking_datetime_of(&Value::Date(date)).unwrap(), v!("2025-11-21 00:00:00"));
        // a falsy value gives False
        assert_eq!(tracking_datetime_of(&v!(false)).unwrap(), v!(false));
        // a plain date string parses too (fields.Date.from_string)
        assert_eq!(tracking_datetime_of(&v!("2025-11-21")).unwrap(), v!("2025-11-21 00:00:00"));
    }

    #[test]
    fn test_selection_helpers_follow_the_python_dict_semantics() {
        let selection = v!([v!(["draft", "Draft"]), v!(["posted", "Posted"]), v!(["draft", "Brouillon"])]);
        // dict(selection).get(key, key): the last pair of a duplicated key wins
        assert_eq!(selection_get(&selection, &v!("draft")).unwrap(), v!("Brouillon"));
        assert_eq!(selection_get(&selection, &v!("missing")).unwrap(), v!("missing"));
        // dict(selection)[key]: a missing key is a KeyError
        assert_eq!(selection_index(&selection, &v!("posted")).unwrap(), v!("Posted"));
        let err = selection_index(&selection, &v!("missing")).unwrap_err();
        assert_eq!(err.exception_type(), "RuntimeError");
    }
}
