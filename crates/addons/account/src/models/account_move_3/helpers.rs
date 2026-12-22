//! Shared helpers of the `account.move` methods ported by this unit
//! (`odoo/addons/account/models/account_move.py` L1583-3076): the shapes the
//! dynamic calls carry, the `formatLang` / `format_date` / `get_lang` helpers
//! of `tools.misc`, and a consecutive `groupby`.

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::misc::{CurrencyInfo, LangInfo, RoundingMethod};

// ---------------------------------------------------------------------------
// Module constants of `account_move.py` used by this range. They belong to
// unit account-mdl-account_move (`account_move.rs`), which owns lines 1-78;
// units cannot reference each other, so this unit keeps a local transcription.
// INTEGRATION: point these back to `account_move::BYPASS_LOCK_CHECK` once the
// units are merged.
// ---------------------------------------------------------------------------

/// `BYPASS_LOCK_CHECK = object()` (account_move.py:78): the sentinel the
/// writers put in the context to skip the fiscal lock-date checks. Python
/// compares it by identity; the port uses this marker value compared with
/// Python equality (the convention of the committed `account_move.rs`).
#[allow(non_snake_case)]
pub fn BYPASS_LOCK_CHECK() -> Value {
    v!("BYPASS_LOCK_CHECK")
}

// ---------------------------------------------------------------------------
// Dynamic-call shapes (a recordset cannot travel through `call`, contract §14)
// ---------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic call carries. A stored id
/// travels as an `Int`, a record under construction as the `__new_id__`
/// object the ORM itself uses (see [`NewId::to_value`]); an empty recordset is
/// falsy (`False`), like in Python. A singleton travels as a bare `Int`, a
/// multi as a list.
pub fn ids_value(recs: &Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value)),
    }
}

/// The ids a dynamic-call argument stands for (an id, an `__new_id__` object,
/// a list of those, or a falsy value).
pub fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(_) | Value::Object(_) => {
            if let Ok(id) = Id::from_value(value) {
                ids.push(id);
            }
        }
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                for item in items {
                    if let Ok(id) = Id::from_value(item) {
                        ids.push(id);
                    }
                }
            }
        }
        _ => {}
    }
    ids
}

/// Browse the ids a dynamic-call argument stands for on ``model`` (the
/// counterpart of [`ids_value`]).
pub fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => ids_value(&recs),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => recs_of_value(&value, model),
    }
}

// ---------------------------------------------------------------------------
// `move.is_invoice()` and friends (account_move.py:7405-7446, another unit):
// dispatch through the registry like every in-tree caller does.
// ---------------------------------------------------------------------------

/// `move.is_invoice(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_invoice(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv.call("is_invoice", &[Value::from(include_receipts)], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

/// `move.is_sale_document(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_sale_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_sale_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `move.is_purchase_document(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_purchase_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_purchase_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `move.is_inbound(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_inbound(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv.call("is_inbound", &[Value::from(include_receipts)], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

/// `move.is_refund()` through the dynamic dispatch.
pub(crate) async fn is_refund(mv: &Records) -> OdooResult<bool> {
    let ret = mv.call("is_refund", &[], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

/// The id of the origin record (`move._origin.id`): the own id of a stored
/// record, the origin id of a record under construction, `None` otherwise
/// (Python: `None`, which the sort keys of `_get_rounded_base_and_tax_lines`
/// treat as a `TypeError`).
pub fn origin_db_id(recs: &Records) -> Option<i64> {
    let id = recs.ids().first()?;
    match id {
        Id::Db(id) => Some(*id),
        Id::New(new_id) => new_id.origin(),
    }
}

// ---------------------------------------------------------------------------
// `tools.misc.get_lang` / `formatLang` / `format_date` (misc.py), reduced to
// what `odoo_tools::misc` takes (the callers pass the resolved `LangInfo`).
// ---------------------------------------------------------------------------

/// The `LangInfo` of a `res.lang` data dict (`None` when the record has no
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

/// The language data of a code (`res.lang._get_data(code=...)`).
async fn lang_data_of_code(recs: &Records, code: &str) -> OdooResult<Object> {
    let kwargs = vals! {"code": code};
    match recs.model("res.lang").call("_get_data", &[], &kwargs).await? {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        _ => Ok(Object::new()),
    }
}

/// `tools.misc.get_lang(self.env)` (misc.py:1277): the language data of the
/// environment. The Python fallback chain (context lang, user lang, company
/// partner lang, then english or the first installed language) is reduced to
/// the context lang, then `en_US`, then the built-in `en_US` data, like the
/// base `res.lang` port (see the status file).
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    for code in candidates {
        let data = lang_data_of_code(recs, &code).await?;
        if let Some(info) = lang_info_of_data(&data) {
            return Ok(info);
        }
    }
    Ok(LangInfo::default_en_us())
}

/// The `CurrencyInfo` of a `res.currency` record (the currency argument of
/// `odoo_tools::misc::format_lang`).
pub(crate) async fn currency_info_of(currency: &Records) -> OdooResult<CurrencyInfo> {
    let symbol = currency.get("symbol").await?;
    let symbol = symbol.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let position = currency.get("position").await?.to_string();
    let decimal_places = currency.get("decimal_places").await?.as_i64().unwrap_or(0) as i32;
    Ok(CurrencyInfo { symbol, position, decimal_places })
}

/// `tools.misc.formatLang(self.env, value, currency_obj=currency)`
/// (misc.py:955): the default `digits=2`, `grouping=True`, `dp=None`,
/// `rounding_method='HALF-EVEN'`, `rounding_unit='decimals'`.
pub(crate) async fn format_lang_env(
    recs: &Records,
    value: f64,
    currency: Option<&Records>,
) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    let info = match currency {
        Some(currency) if !currency.is_empty() => Some(currency_info_of(currency).await?),
        _ => None,
    };
    odoo_tools::misc::format_lang(&lang, value, 2, true, None, info.as_ref(), RoundingMethod::HalfEven, "decimals")
}

/// `tools.misc.format_date(self.env, value, date_format=None)` (misc.py:1932).
pub(crate) async fn format_date_env(recs: &Records, value: &Value) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    odoo_tools::misc::format_date(value, &lang, None)
}

// ---------------------------------------------------------------------------
// `itertools.groupby(records, key=lambda r: r.field)` (consecutive grouping)
// ---------------------------------------------------------------------------

/// The consecutive groups of ``recs`` by the raw value of ``field`` (the
/// record id of a many2one, its value otherwise): Python
/// `groupby(records, key=lambda r: r.<field>)`, which the port resolves
/// through the field value (two records share a key exactly when their
/// many2one ids are equal).
pub(crate) async fn groupby_field(recs: &Records, field: &str) -> OdooResult<Vec<(Value, Vec<Records>)>> {
    let mut groups: Vec<(Value, Vec<Records>)> = Vec::new();
    for record in recs.iter() {
        let key = record.get(field).await?;
        match groups.last_mut() {
            // a `Value` compares with Python equality
            Some((last_key, members)) if *last_key == key => members.push(record),
            _ => groups.push((key, vec![record])),
        }
    }
    Ok(groups)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ids_of_value_shapes() {
        // a stored id, a list of stored ids, a falsy value
        assert_eq!(ids_of_value(&Value::Int(7)), vec![Id::Db(7)]);
        assert_eq!(ids_of_value(&v!([1, 2])), vec![Id::Db(1), Id::Db(2)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&null).is_empty());
    }

    #[test]
    fn test_ids_of_value_round_trips_a_new_id() {
        // the `__new_id__` object the ORM carries through ordinary values
        let new_id = Id::New(NewId::with_origin_and_ref(42, "line_1"));
        let value = new_id.to_value();
        let ids = ids_of_value(&value);
        assert_eq!(ids.len(), 1);
        assert!(ids[0].is_new());
        assert_eq!(ids[0].origin(), Some(42));
    }

    #[test]
    fn test_bypass_lock_check_marker() {
        // identity in Python, equality of the marker value in the port
        assert_eq!(BYPASS_LOCK_CHECK(), BYPASS_LOCK_CHECK());
        assert_ne!(BYPASS_LOCK_CHECK(), Value::Bool(true));
        assert_ne!(BYPASS_LOCK_CHECK(), Value::Null);
    }
}
