//! Shared helpers of the `account.move` methods ported by this unit
//! (`odoo/addons/account/models/account_move.py` L7470-8501): the shapes the
//! dynamic calls carry, the `formatLang` / `format_date` / `format_amount`
//! helpers of `tools.misc`, and the generic recordset references.
//!
//! The dynamic-call shapes and the format helpers shared with the sibling
//! unit are re-exported from [`crate::models::account_move_3::helpers`] (the
//! two ports were transcriptions of each other); this file keeps only the
//! helpers new in this range.

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::misc::LangInfo;

pub(crate) use super::super::account_move_3::helpers::{
    call_recs, call_value, format_date_env, format_lang_env, ids_of_value, ids_value, is_invoice,
    is_inbound, is_purchase_document, is_sale_document, recs_of_value,
};

// ---------------------------------------------------------------------------
// `tools.misc.get_lang` / `format_date` / `format_amount` (misc.py) with an
// explicit language code — the range's addition over the shared helpers.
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
    let info = crate::models::account_move_3::helpers::currency_info_of(currency).await?;
    odoo_tools::misc::format_amount(&lang, amount, &info, true)
}

// ---------------------------------------------------------------------------
// Generic recordset references: a `Records` cannot travel through the calling
// convention (contract §14), so a method taking a recordset of an unknown
// model receives a `[model_name, ids]` reference and browses it in the current
// environment (the convention of `web` `extensions/ir_qweb_fields.rs`).
// ---------------------------------------------------------------------------

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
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
