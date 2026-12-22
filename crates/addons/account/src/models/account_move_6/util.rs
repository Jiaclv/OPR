//! The small shared utilities of
//! `odoo/addons/account/models/account_move.py` lines 6056-7468 (unit
//! account-mdl-account_move_6): record ids as `Value`s (a recordset cannot
//! travel through a dynamic call, contract §13), the dynamic-call shorthands,
//! the language/currency formatting helpers (`get_lang`, `formatLang`,
//! `format_date`) and the grouped-map lookup.

use odoo::prelude::*;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::RoundingMethod;
use odoo_tools::misc::{format_date, format_lang, CurrencyInfo, LangInfo};

// ---------------------------------------------------------------------------
// Record ids as `Value`s (SQL parameters need plain ids, dynamic calls carry
// the RPC shape of a recordset)
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` to the SQL layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `self.ids` as the list-of-int `Value` an SQL parameter carries
/// (`ANY(%s)` / `in %s` of a domain: a Python list renders `ARRAY[...]`).
pub(crate) fn ids_param(recs: &Records) -> OdooResult<Value> {
    Ok(Value::Array(recs.int_ids()?.into_iter().map(Value::Int).collect()))
}

/// `tuple(self.ids)` as an SQL parameter (`IN %s`, rendered `(...)`).
pub(crate) fn ids_tuple_param(recs: &Records) -> OdooResult<Value> {
    Ok(Value::Tuple(recs.int_ids()?.into_iter().map(Value::Int).collect()))
}

/// The id of a one-record recordset as the `Value` a dynamic call or a vals
/// dict carries (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_value(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

// ---------------------------------------------------------------------------
// Dynamic-call shorthands (a `Ret` back into the shape the caller needs)
// ---------------------------------------------------------------------------

/// The `Value` a dynamic call returned: `Ret::None` reads as the falsy
/// `False`, a recordset result as its ids.
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// `ret.value` when a dynamic call is known to return a value.
pub(crate) async fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The dict a dynamic call returned.
pub(crate) fn ret_object(ret: Ret, what: &str) -> OdooResult<Object> {
    match ret {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

/// The recordset a dynamic call returned (a `Ret::Value` is read back as ids
/// on ``model``, the RPC shape of a recordset).
pub(crate) fn into_recs(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(value) => recs_of_value(value, model),
    }
}

/// The recordset a `Value` result stands for (the ids of the recordset, the
/// RPC shape a dynamic call carries).
pub(crate) fn recs_of_value(value: Value, model: &Records) -> OdooResult<Records> {
    let mut ids: Vec<Id> = Vec::new();
    match &value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    Ok(model.browse(ids))
}

/// `await call` + [`ret_value`].
pub(crate) async fn call_value(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Value> {
    ret_value(recs.call(method, args, kwargs).await?, method).await
}

/// `await call` + [`ret_object`].
pub(crate) async fn call_object(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Object> {
    ret_object(recs.call(method, args, kwargs).await?, method)
}

/// `await call`, expecting a bool result (`False`/`None` read as `false`).
pub(crate) async fn call_bool(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<bool> {
    Ok(ret_value(recs.call(method, args, kwargs).await?, method).await?.is_truthy())
}

// ---------------------------------------------------------------------------
// Grouped maps (`Records::grouped*` keys by the canonical JSON of the key;
// the lookups are written at the call sites, through the map's iterator, so
// the unit crate never needs to name the `indexmap` type)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Languages and formatting (`tools.misc.get_lang`, `formatLang`,
// `format_date` — the env-resolution is the caller's job in the port)
// ---------------------------------------------------------------------------

/// The `LangInfo` of the environment (`tools.misc.get_lang(self.env)`):
/// the context lang, then `en_US`, then the built-in `en_US` data, like the
/// base `res.lang` port and the account_journal_dashboard unit's helper.
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    for code in candidates {
        let data = call_object(
            &recs.model("res.lang"),
            "_get_data",
            &[],
            &vals! {"code": code},
        )
        .await?;
        if let Some(info) = lang_info_of_data(&data) {
            return Ok(info);
        }
    }
    Ok(LangInfo::default_en_us())
}

/// The [`LangInfo`] of a `res.lang` data dict (`None` when the record has no
/// usable `code`).
fn lang_info_of_data(data: &Object) -> Option<LangInfo> {
    let field = |key: &str| data.get(key).map(Value::to_string);
    Some(LangInfo {
        id: data.get("id").and_then(Value::as_i64).unwrap_or(0),
        code: data.get("code")?.as_str()?.to_string(),
        date_format: field("date_format").unwrap_or_default(),
        time_format: field("time_format").unwrap_or_default(),
        decimal_point: field("decimal_point").unwrap_or_default(),
        thousands_sep: field("thousands_sep").unwrap_or_default(),
        grouping: field("grouping").unwrap_or_default(),
    })
}

/// The `CurrencyInfo` of a `res.currency` record (the `currency_obj` argument
/// of `formatLang` and the object `round`/`compare_amounts`/`is_zero` are
/// called on).
pub(crate) async fn currency_info(currency: &Records) -> OdooResult<CurrencyInfo> {
    let symbol = currency.get("symbol").await?;
    let symbol = symbol.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let position = currency.get("position").await?.to_string();
    let decimal_places = currency.get("decimal_places").await?.as_i64().unwrap_or(0) as i32;
    Ok(CurrencyInfo { symbol, position, decimal_places })
}

/// `tools.misc.formatLang(self.env, value, currency_obj=currency)`
/// (misc.py:955): the default `digits=2`, `grouping=True`, `dp=None`,
/// `rounding_method='HALF-EVEN'`, `rounding_unit='decimals'`.
pub(crate) async fn format_lang_with_currency(
    recs: &Records,
    value: f64,
    currency: &Records,
) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    let info = currency_info(currency).await?;
    format_lang(&lang, value, 2, true, None, Some(&info), RoundingMethod::HalfEven, "decimals")
}

/// `tools.misc.format_date(self.env, date)` (misc.py:843): the date in the
/// environment language's `date_format`.
pub(crate) async fn format_date_value(recs: &Records, date: &Value) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    format_date(date, &lang, None)
}

/// `tools.misc.format_date(self.env, date)` for an already-parsed date.
pub(crate) async fn format_date_naive(
    recs: &Records,
    date: chrono::NaiveDate,
) -> OdooResult<String> {
    format_date_value(recs, &Value::Date(date)).await
}

// ---------------------------------------------------------------------------
// Dates read from `Value`s
// ---------------------------------------------------------------------------

/// A date value read from a field (`False` / `None` read as no date).
pub(crate) fn date_of_value(value: &Value) -> OdooResult<Option<chrono::NaiveDate>> {
    match value {
        Value::Null | Value::Bool(false) => Ok(None),
        value => value
            .as_date()
            .map(Some)
            .ok_or_else(|| OdooError::internal(format!("expected a date, got {}", value.py_repr()))),
    }
}

/// A float read from a field, `0.0` for a falsy one (the Python
/// `value or 0.0`).
pub(crate) fn float_or_zero(value: &Value) -> f64 {
    if value.is_truthy() {
        value.as_f64().unwrap_or(0.0)
    } else {
        0.0
    }
}
