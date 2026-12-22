//! Shared helpers of the `account.move` methods ported by this unit
//! (`odoo/addons/account/models/account_move.py` L7470-8501): the shapes the
//! dynamic calls carry, the `formatLang` / `format_date` / `format_amount`
//! helpers of `tools.misc`, and the generic recordset references.
//!
//! The dynamic-call shapes are transcribed from unit
//! account-mdl-account_move_3 (`account_move_3/helpers.rs`), which units
//! cannot reference. INTEGRATION: point the callers back to
//! `account_move_3::helpers::{ids_value, ids_of_value, recs_of_value,
//! call_value, call_recs, is_invoice, ...}` once the units are merged.

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::misc::{CurrencyInfo, LangInfo, RoundingMethod};

// ---------------------------------------------------------------------------
// Dynamic-call shapes (a recordset cannot travel through `call`, contract §14)
// ---------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic call carries. A stored id
/// travels as an `Int`, a record under construction as the `__new_id__`
/// object the ORM itself uses; an empty recordset is falsy (`False`), like in
/// Python. A singleton travels as a bare `Int`, a multi as a list.
pub(crate) fn ids_value(recs: &Records) -> Value {
    match recs.len() {
        0 => Value::Bool(false),
        1 => recs.ids()[0].to_value(),
        _ => Value::from_vec(recs.ids().iter().map(Id::to_value)),
    }
}

/// The ids a dynamic-call argument stands for (an id, an `__new_id__` object,
/// a list of those, or a falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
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
pub(crate) fn recs_of_value(value: &Value, model: &Records) -> Records {
    model.browse(ids_of_value(value))
}

/// The value of a dynamic-call result known to carry a value (`Ret::None`
/// reads as the falsy `False`; a recordset result reads as its ids).
pub(crate) fn call_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => ids_value(&recs),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn call_recs(ret: Ret, model: &Records) -> Records {
    match ret {
        Ret::Records(recs) => recs,
        Ret::None => model.browse(()),
        Ret::Value(value) => recs_of_value(&value, model),
    }
}

// ---------------------------------------------------------------------------
// `mv.is_invoice()` and friends (account_move.py:7405-7446, another unit):
// dispatch through the registry like every in-tree caller does.
// ---------------------------------------------------------------------------

/// `mv.is_invoice(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_invoice(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv.call("is_invoice", &[Value::from(include_receipts)], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_sale_document(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_sale_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_sale_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_purchase_document(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_purchase_document(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv
        .call("is_purchase_document", &[Value::from(include_receipts)], &Object::new())
        .await?;
    Ok(call_value(ret).is_truthy())
}

/// `mv.is_inbound(include_receipts)` through the dynamic dispatch.
pub(crate) async fn is_inbound(mv: &Records, include_receipts: bool) -> OdooResult<bool> {
    let ret = mv.call("is_inbound", &[Value::from(include_receipts)], &Object::new()).await?;
    Ok(call_value(ret).is_truthy())
}

// ---------------------------------------------------------------------------
// `tools.misc.get_lang` / `formatLang` / `format_date` / `format_amount`
// (misc.py), reduced to what `odoo_tools::misc` takes (the callers pass the
// resolved `LangInfo`).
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
/// the given ``lang_code``, the context lang, then `en_US`, then the built-in
/// `en_US` data, like the base `res.lang` port (see the status file).
pub(crate) async fn get_lang_with_code(recs: &Records, lang_code: Option<&str>) -> OdooResult<LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = lang_code.filter(|code| !code.is_empty()) {
        candidates.push(code.to_string());
    }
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

/// `tools.misc.get_lang(self.env)` (misc.py:1277) without a language code.
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<LangInfo> {
    get_lang_with_code(recs, None).await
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
/// (misc.py:1311): the default `digits=2`, `grouping=True`, `dp=None`,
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

/// `tools.misc.format_date(self.env, value, date_format=None)` (misc.py:1384).
pub(crate) async fn format_date_env(recs: &Records, value: &Value) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    odoo_tools::misc::format_date(value, &lang, None)
}

/// `tools.misc.format_date(self.env, value, lang_code=...)` (misc.py:1384)
/// with an explicit language code.
pub(crate) async fn format_date_with_code(
    recs: &Records,
    value: &Value,
    lang_code: Option<&str>,
) -> OdooResult<String> {
    let lang = get_lang_with_code(recs, lang_code).await?;
    odoo_tools::misc::format_date(value, &lang, None)
}

/// `tools.misc.format_amount(self.env, amount, currency, lang_code=...)`
/// (misc.py:1608): the default `trailing_zeroes=True`.
pub(crate) async fn format_amount_env(
    recs: &Records,
    amount: f64,
    currency: &Records,
    lang_code: Option<&str>,
) -> OdooResult<String> {
    let lang = get_lang_with_code(recs, lang_code).await?;
    let info = currency_info_of(currency).await?;
    odoo_tools::misc::format_amount(&lang, amount, &info, true)
}

// ---------------------------------------------------------------------------
// Generic recordset references: a `Records` cannot travel through the calling
// convention (contract §14), so a method taking a recordset of an unknown
// model receives a `[model_name, ids]` reference and browses it in the current
// environment (the convention of `web` `extensions/ir_qweb_fields.rs`).
// ---------------------------------------------------------------------------

/// The `[model_name, ids]` reference of a recordset, to pass through a dynamic
/// call (see [`record_of_reference`]).
pub fn record_reference(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id {
            Id::Db(id) => ids.push(Value::Int(*id)),
            Id::New(_) => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    Ok(v!([recs.model_name(), ids]))
}

/// The recordset a `[model_name, ids]` reference stands for (see
/// [`record_reference`]): the second element is the ids list, a single id, or
/// a falsy value.
pub(crate) fn record_of_reference(recs: &Records, value: &Value) -> OdooResult<Records> {
    let pair = value.as_slice().ok_or_else(|| {
        OdooError::internal(format!(
            "the record reference must be a [model_name, ids] pair, got {}",
            value.py_repr(),
        ))
    })?;
    let model_name = pair
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the record reference has no model name"))?;
    let ids = pair.get(1).unwrap_or(&Value::Bool(false));
    Ok(recs.env().model(model_name).browse(ids_of_value(ids)))
}
