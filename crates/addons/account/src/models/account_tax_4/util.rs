//! The shared helpers of `odoo/addons/account/models/account_tax.py` lines
//! 3055-4539 (unit account-mdl-account_tax_4): the dynamic-call shorthands,
//! the base-line dict accessors and the currency operations.
//!
//! The base lines / tax data of the taxes computation are Python dicts; the
//! port carries them as `Value`s with the shapes the dynamic-call convention
//! gives them (see the module documentation of `account_tax_4`):
//!
//! - a recordset inside a dict is its id(s) in the RPC shape of a field read:
//!   a singleton recordset is `Value::Int` (or `Value::Bool(false)` when
//!   empty), an x2many recordset a list of ids (empty list when empty);
//! - a Python dict used as a mapping key (`frozendict`, a recordset key) is
//!   its canonical JSON text ([`map_key`]);
//! - the Python callables the helpers take (`grouping_function`,
//!   `aggregate_function`, `filter_function`, `populate_function`,
//!   `exclude_function`) cannot travel through the dynamic-call convention:
//!   the registered methods only accept `None`, a truthy value hits the
//!   `todo!` seam;
//! - the Python methods that mutate the base lines in place and return `None`
//!   return the mutated list instead (the port's mutator convention, see
//!   [`mutator_list`]).

use odoo::prelude::*;
use odoo_orm::method::Ret;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::helpers::can_be_discounted;

// ---------------------------------------------------------------------------
// Record ids as `Value`s (SQL parameters and base-line dicts carry plain ids)
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` to the SQL layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `record.id`: the id of a singleton recordset as the `Value` a base-line
/// dict carries (`False` for an empty recordset).
pub(crate) fn id_value(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// A recordset read back from the id `Value` a base-line dict carries
/// (`False`/`None` for an empty recordset, a singleton id or a list of ids).
pub(crate) fn recs_of_value(recs: &Records, model: &str, value: &Value) -> OdooResult<Records> {
    let ids: Vec<Id> = match value {
        Value::Null | Value::Bool(false) => Vec::new(),
        Value::Int(id) => vec![Id::Db(*id)],
        items @ (Value::Array(_) | Value::Tuple(_)) => items
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|v| v.as_i64().map(Id::Db))
            .collect(),
        other => {
            return Err(OdooError::internal(format!(
                "expected a record id or a list of ids, got {}",
                other.py_repr()
            )))
        }
    };
    Ok(recs.model(model).browse(ids))
}

/// The `company` argument as a `res.company` recordset (recordsets travel
/// through the dynamic-call convention as their ids).
pub(crate) fn company_recs(recs: &Records, company: &Value) -> OdooResult<Records> {
    recs_of_value(recs, "res.company", company)
}

/// `company.currency_id`: the currency id `Value` of the company id `Value`
/// (`False` for an empty company, like the Python field read).
pub(crate) async fn company_currency(recs: &Records, company: &Value) -> OdooResult<Value> {
    let company = company_recs(recs, company)?;
    id_value(&company.recs("currency_id").await?)
}

// ---------------------------------------------------------------------------
// Currency operations (`res.currency`, unit base-res-currency, through the
// dynamic call)
// ---------------------------------------------------------------------------

/// `currency.round(value)` (res_currency.py:81).
pub(crate) async fn currency_round(recs: &Records, currency: &Value, amount: f64) -> OdooResult<f64> {
    let currency = recs_of_value(recs, "res.currency", currency)?;
    ret_f64(
        currency.call("round", &[Value::from(amount)], &Object::new()).await?,
        "res.currency.round",
    )
}

/// `currency.is_zero(value)` (res_currency.py:95).
pub(crate) async fn currency_is_zero(recs: &Records, currency: &Value, amount: f64) -> OdooResult<bool> {
    let currency = recs_of_value(recs, "res.currency", currency)?;
    ret_bool(
        currency.call("is_zero", &[Value::from(amount)], &Object::new()).await?,
        "res.currency.is_zero",
    )
}

/// `currency.rounding`: the rounding factor of the currency.
pub(crate) async fn currency_rounding(recs: &Records, currency: &Value) -> OdooResult<f64> {
    let currency = recs_of_value(recs, "res.currency", currency)?;
    let rounding = currency.get("rounding").await?;
    rounding
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("expected a float rounding, got {rounding}")))
}

/// `currency.decimal_places`: the decimal places of the currency.
pub(crate) async fn currency_decimal_places(recs: &Records, currency: &Value) -> OdooResult<i64> {
    let currency = recs_of_value(recs, "res.currency", currency)?;
    let places = currency.get("decimal_places").await?;
    places
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("expected an int decimal_places, got {places}")))
}

// ---------------------------------------------------------------------------
// Dynamic-call shorthands (a `Ret` back into the shape the caller needs)
// ---------------------------------------------------------------------------

/// `ret.value` when a dynamic call is known to return a value.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// A `f64` a dynamic call returned.
pub(crate) fn ret_f64(ret: Ret, what: &str) -> OdooResult<f64> {
    ret_value(ret, what)?
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a float")))
}

/// A `bool` a dynamic call returned.
pub(crate) fn ret_bool(ret: Ret, what: &str) -> OdooResult<bool> {
    Ok(ret_value(ret, what)?.is_truthy())
}

/// `await call` + [`ret_value`].
pub(crate) async fn call_value(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Value> {
    ret_value(recs.call(method, args, kwargs).await?, method)
}

/// `await call`, expecting a bool result (`False`/`None` read as `false`).
pub(crate) async fn call_bool(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<bool> {
    ret_bool(recs.call(method, args, kwargs).await?, method)
}

// ---------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------

/// A required argument: Python raises a `TypeError` when one is missing.
pub(crate) fn required<T: FromValue>(p: &mut Params<'_>, name: &str) -> OdooResult<T> {
    match p.opt::<Value>(name)? {
        Some(value) => T::from_value(&value),
        None => Err(OdooError::internal(format!("missing required argument {name:?}"))),
    }
}

// ---------------------------------------------------------------------------
// Base-line dict accessors (Python dict semantics; a missing key is a
// `KeyError`, i.e. an internal error in the port)
// ---------------------------------------------------------------------------

/// The `Object` a base line / tax details / tax data `Value` carries.
pub(crate) fn as_obj(value: &Value) -> OdooResult<&Object> {
    value
        .as_object()
        .ok_or_else(|| OdooError::internal(format!("expected a dict, got {}", value.py_repr())))
}

/// The `Object` a base line `Value` carries, mutably.
pub(crate) fn as_obj_mut(value: &mut Value) -> OdooResult<&mut Object> {
    if value.as_object_mut().is_none() {
        return Err(OdooError::internal(format!("expected a dict, got {}", value.py_repr())));
    }
    Ok(value.as_object_mut().expect("checked above"))
}

/// `d[key]`: a missing key is a `KeyError`.
pub(crate) fn req(obj: &Object, key: &str) -> OdooResult<Value> {
    obj.get(key)
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("KeyError: {key:?} in {}", Value::Object(obj.clone()).py_repr())))
}

/// `d.get(key)`: `None` when the key is missing (the default is not taken
/// into account here, the caller decides).
pub(crate) fn opt(obj: &Object, key: &str) -> Option<Value> {
    obj.get(key).cloned()
}

/// `d[key]` as a float.
pub(crate) fn req_float(obj: &Object, key: &str) -> OdooResult<f64> {
    let value = req(obj, key)?;
    value
        .to_f64()
        .ok_or_else(|| OdooError::internal(format!("expected a float for {key:?}, got {value}")))
}

/// `d[key]` as a list of items.
pub(crate) fn req_list(obj: &Object, key: &str) -> OdooResult<Vec<Value>> {
    let value = req(obj, key)?;
    value_list(&value)
}

/// A list `Value` as its items (`tuple` accepted, like Python's iterables).
pub(crate) fn value_list(value: &Value) -> OdooResult<Vec<Value>> {
    match value {
        Value::Array(items) | Value::Tuple(items) => Ok(items.clone()),
        other => Err(OdooError::internal(format!("expected a list, got {}", other.py_repr()))),
    }
}

/// `d[key] += delta` on a dict `Value` (the Python in-place increments).
pub(crate) fn add_field(obj: &mut Value, key: &str, delta: f64) -> OdooResult<()> {
    let current = req_float(as_obj(obj)?, key)?;
    obj.insert(key, Value::from(current + delta));
    Ok(())
}

/// `d[key] = value` on a dict `Value`.
pub(crate) fn set_field(obj: &mut Value, key: &str, value: Value) -> OdooResult<()> {
    if obj.as_object_mut().is_none() {
        return Err(OdooError::internal(format!("expected a dict, got {}", obj.py_repr())));
    }
    obj.insert(key, value);
    Ok(())
}

/// `d[key] += delta` on an `Object` (the Python in-place increments).
pub(crate) fn add_obj_field(obj: &mut Object, key: &str, delta: f64) -> OdooResult<()> {
    let current = req_float(obj, key)?;
    obj.insert(key.to_string(), Value::from(current + delta));
    Ok(())
}

/// The canonical JSON text of a `Value` used as a Python mapping key
/// (`frozendict`, a recordset): the key of the port's grouped maps.
pub(crate) fn map_key(value: &Value) -> String {
    value.to_json().to_string()
}

/// The ids a recordset `Value` carries (`False`/`None` for an empty
/// recordset, a singleton id or a list of ids).
pub(crate) fn ids_of_value(value: &Value) -> OdooResult<Vec<i64>> {
    match value {
        Value::Null | Value::Bool(false) => Ok(Vec::new()),
        Value::Int(id) => Ok(vec![*id]),
        items @ (Value::Array(_) | Value::Tuple(_)) => items
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(|v| {
                v.to_i64()
                    .ok_or_else(|| OdooError::internal(format!("expected an id, got {v}")))
            })
            .collect(),
        other => Err(OdooError::internal(format!(
            "expected a record id or a list of ids, got {}",
            other.py_repr()
        ))),
    }
}

/// `tax.id` in `taxes_to_exclude`: whether the tax id `Value` is in the ids.
pub(crate) fn ids_contains(ids: &[i64], tax: &Value) -> OdooResult<bool> {
    let tax_id = tax
        .as_i64()
        .or_else(|| match tax {
            Value::Bool(false) => Some(0),
            _ => None,
        })
        .ok_or_else(|| OdooError::internal(format!("expected a record id, got {}", tax.py_repr())))?;
    Ok(ids.contains(&tax_id))
}

/// Python `str(tax.id)`: the digits of a record id, `"False"` for an empty
/// recordset (Python's `str(False)`).
pub(crate) fn str_of_id(value: &Value) -> OdooResult<String> {
    match value {
        Value::Int(id) => Ok(id.to_string()),
        Value::Bool(false) => Ok("False".to_string()),
        other => Err(OdooError::internal(format!(
            "expected a record id, got {}",
            other.py_repr()
        ))),
    }
}

/// `(index, factor)` — one `plus_factors`/`neg_factors` entry of
/// `_normalize_target_factors` (a Python tuple).
pub(crate) fn index_factor(pair: &Value) -> OdooResult<(usize, f64)> {
    let items = value_list(pair)?;
    let index = items
        .first()
        .and_then(Value::as_i64)
        .ok_or_else(|| OdooError::internal("expected an (index, factor) pair"))?;
    let factor = items
        .get(1)
        .and_then(Value::to_f64)
        .ok_or_else(|| OdooError::internal("expected an (index, factor) pair"))?;
    Ok((index.max(0) as usize, factor))
}

/// The mutated list a base-lines mutator returns (the port's convention for
/// the Python methods that mutate their argument and return `None`): the
/// length is checked to fail loudly when the callee has not been ported to
/// the convention yet, instead of silently continuing with unmutated dicts.
pub(crate) fn mutator_list(value: &Value, expected_len: usize, what: &str) -> OdooResult<Vec<Value>> {
    let items = value_list(value)?;
    if items.len() != expected_len {
        return Err(OdooError::internal(format!(
            "{what} did not return the {expected_len} mutated base lines (the port's mutator \
             convention: mutators return the updated list, see unit account_tax_4)"
        )));
    }
    Ok(items)
}

// ---------------------------------------------------------------------------
// The `_aggregate_base_lines_tax_details` seam (unit account_tax_3)
// ---------------------------------------------------------------------------

/// The two grouping functions `_reduce_base_lines_to_target_amount` and
/// `_round_raw_total_excluded` pass to `_aggregate_base_lines_tax_details`
/// (account_tax.py:3609, :3624, :4465): local Python closures, which cannot
/// travel through the dynamic-call convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AggregateGrouping {
    /// `def grouping_function_total(base_line, tax_data): return True` —
    /// every line and tax aggregates under one single key.
    Total,
    /// `def grouping_function_tax(base_line, tax_data): return str(tax_data['tax'].id) if tax_data else None`
    /// — one key per tax, the tax-less line under `None`.
    TaxIdStr,
}

/// The values of `_aggregate_base_lines_aggregated_values` (account_tax.py:2714):
/// one (grouping key, values) pair per grouping key, in the dict's order.
pub(crate) type GroupedAggregatedValues = Vec<(Value, Object)>;

/// `_aggregate_base_lines_tax_details` + `_aggregate_base_lines_aggregated_values`
/// (account_tax.py:2697-2758, unit account_tax_3) composed: the per-grouping-key
/// aggregated values of the whole set of base lines.
///
/// The Python passes a local callable grouping function, which cannot travel
/// through the dynamic-call convention; the port drives unit account_tax_3's
/// aggregation helpers with the [`Grouping`] variant standing for it.
pub(crate) async fn aggregate_values_per_grouping_key(
    recs: &Records,
    base_lines: &[Value],
    grouping: AggregateGrouping,
) -> OdooResult<GroupedAggregatedValues> {
    let grouping = match grouping {
        // `grouping_function_total(base_line, tax_data): return True`
        AggregateGrouping::Total => crate::models::account_tax_3::aggregate::Grouping::Global,
        // `grouping_function_tax(base_line, tax_data): return str(tax_data['tax'].id) if tax_data else None`
        AggregateGrouping::TaxIdStr => crate::models::account_tax_3::aggregate::Grouping::TaxIdStr,
    };
    let base_line_objects = base_lines
        .iter()
        .map(Object::from_value)
        .collect::<OdooResult<Vec<_>>>()?;
    let pairs = crate::models::account_tax_3::aggregate::aggregate_base_lines_tax_details(
        recs,
        &base_line_objects,
        grouping,
    )
    .await?;
    let values_per_grouping_key =
        crate::models::account_tax_3::aggregate::aggregate_base_lines_aggregated_values(&pairs)?;
    // `(grouping_key, values)` pairs, in the dict's order
    Ok(values_per_grouping_key
        .iter()
        .map(|(_json_key, entry)| (entry.key.clone().unwrap_or(Value::Null), entry.values.clone()))
        .collect())
}

// ---------------------------------------------------------------------------
// The exclude rule of `_dispatch_taxes_into_new_base_lines`
// ---------------------------------------------------------------------------

/// The optional Python callables the helpers of this range take (they operate
/// on the dict data and stay synchronous). They cannot travel through the
/// dynamic-call convention: the registered methods only accept `None`, a
/// truthy value hits the `todo!` seam.
pub(crate) type UserPredicate1<'a> = &'a (dyn Fn(&Value) -> OdooResult<bool> + Send + Sync + 'a);
pub(crate) type UserPredicate2<'a> = &'a (dyn Fn(&Value, &Value) -> OdooResult<bool> + Send + Sync + 'a);
pub(crate) type UserGrouping<'a> = &'a (dyn Fn(&Value) -> OdooResult<Object> + Send + Sync + 'a);
pub(crate) type UserAggregate<'a> = &'a (dyn Fn(&mut Value, &Value) -> OdooResult<()> + Send + Sync + 'a);
pub(crate) type UserPopulate<'a> = &'a (dyn Fn(&Value, &Value, &mut Object) -> OdooResult<()> + Send + Sync + 'a);

/// The `exclude_function(base_line, tax_data)` of
/// `_dispatch_taxes_into_new_base_lines` (account_tax.py:3973). The port
/// carries the form the Python code itself builds — the
/// `dispatch_exclude_function` of `_prepare_discountable_base_lines` /
/// `_prepare_base_lines_for_down_payment` (account_tax.py:3855/:3924) — and
/// rejects the caller-supplied callables at the registered-method seams.
pub(crate) enum Exclude<'a> {
    /// `not tax_data['tax']._can_be_discounted() or (exclude_function and exclude_function(base_line, tax_data))`
    NotDiscountable(Option<UserPredicate2<'a>>),
}

/// `dispatch_exclude_function` (account_tax.py:3855/:3924): whether the tax
/// data is excluded from the computation.
pub(crate) async fn is_excluded(
    recs: &Records,
    exclude: &Exclude<'_>,
    base_line: &Value,
    tax_data: &Value,
) -> OdooResult<bool> {
    match exclude {
        Exclude::NotDiscountable(exclude_function) => {
            // `tax_data['tax']._can_be_discounted()`
            let tax = req(as_obj(tax_data)?, "tax")?;
            let tax_recs = recs_of_value(recs, "account.tax", &tax)?;
            if !can_be_discounted(&tax_recs).await? {
                return Ok(true);
            }
            match exclude_function {
                Some(f) => f(base_line, tax_data),
                None => Ok(false),
            }
        }
    }
}
