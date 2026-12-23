//! Port of the module-level helpers of
//! `odoo/addons/mail/models/mail_render_mixin.py` (unit
//! mail-mdl-mail_render_mixin): `BYPASS_RESTRICTED_RENDERING`,
//! `format_date`, `format_datetime`, `format_time` and `render_res_ids`.

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::misc;

/// `BYPASS_RESTRICTED_RENDERING = object()` (mail_render_mixin.py:23): the
/// sentinel `_is_restricted` compares the `bypass_restricted_rendering`
/// context key against. A Python object identity has no `Value`; the port
/// carries this marker string in contexts — the same marker the composer
/// mixin unit transcribed (`composer_mixin.rs`). INTEGRATION: keep a single
/// constant and the same marker on both sides.
pub const BYPASS_RESTRICTED_RENDERING: &str = "__opr_bypass_restricted_rendering__";

/// Whether the `bypass_restricted_rendering` context value is the
/// [`BYPASS_RESTRICTED_RENDERING`] sentinel (`value is
/// BYPASS_RESTRICTED_RENDERING`).
pub fn bypasses_restricted_rendering(context: &Object) -> bool {
    matches!(
        context.get("bypass_restricted_rendering"),
        Some(Value::Str(marker)) if marker == BYPASS_RESTRICTED_RENDERING
    )
}

/// `format_date(env, date, pattern=False, lang_code=False)`
/// (mail_render_mixin.py:26): the date formatted for the lang, or the value
/// unchanged when the lang is unknown.
///
/// DEVIATION: Python catches `babel.core.UnknownLocaleError` and returns the
/// date; the port's formatter (odoo-tools) has no unknown-locale error — it
/// falls back on the en_US patterns internally — so other errors propagate
/// (see the unit status file).
pub async fn format_date(
    recs: &Records,
    date: &Value,
    pattern: Option<&str>,
    lang_code: Option<&str>,
) -> OdooResult<Value> {
    Ok(Value::from(odoo_orm::lang::format_date(recs, date, lang_code, pattern).await?))
}

/// `format_datetime(env, dt, tz=False, dt_format='medium', lang_code=False)`
/// (mail_render_mixin.py:33).
pub async fn format_datetime(
    recs: &Records,
    dt: &Value,
    tz: Option<&str>,
    dt_format: &str,
    lang_code: Option<&str>,
) -> OdooResult<Value> {
    Ok(Value::from(odoo_orm::lang::format_datetime(recs, dt, tz, dt_format, lang_code).await?))
}

/// `format_time(env, time, tz=False, time_format='medium', lang_code=False)`
/// (mail_render_mixin.py:39).
pub async fn format_time(
    recs: &Records,
    time: &Value,
    tz: Option<&str>,
    time_format: &str,
    lang_code: Option<&str>,
) -> OdooResult<Value> {
    Ok(Value::from(odoo_orm::lang::format_time(recs, time, tz, time_format, lang_code).await?))
}

/// `render_res_ids(model, res_ids, results)` (mail_render_mixin.py:46):
/// render for a list of ids where an id can be falsy. For falsy ids, use an
/// empty recordset.
///
/// Python is a generator yielding one record per truthy id, then the empty
/// recordset when some ids are falsy; it also fills ``results`` for the falsy
/// ids with the value stored at key ``False`` (`results[res_id] =
/// results[False]`). The port returns the records as a list and mutates
/// ``results`` (keyed by [`super::result_key`]).
pub(super) async fn render_res_ids(
    model: &Records,
    res_ids: &[Value],
    results: &mut Object,
) -> OdooResult<Vec<Records>> {
    // Python: `res_ids, falsy_ids = tools.partition(lambda id_: id_ or
    // isinstance(id_, api.NewId), res_ids)` — a `NewId` cannot travel through
    // a dynamic call (contract §13), so the truthy branch keeps the int ids.
    let (truthy, falsy) = misc::partition(Value::is_truthy, res_ids.iter().cloned());
    let truthy_ids: Vec<i64> = truthy.iter().filter_map(Value::as_i64).collect();
    let mut records: Vec<Records> = model
        .browse(truthy_ids)
        .with_context(vals! {"property_selection_get_label": true})
        .iter()
        .collect();
    if falsy.is_empty() {
        return Ok(records);
    }
    records.push(model.browse(()));
    // Python: `results[res_id] = results[False]` — the `False` bucket is the
    // ``""`` the caller seeded `dict.fromkeys(res_ids, "")` with.
    let falsy_default = results.get("False").cloned().unwrap_or_else(|| v!(""));
    for res_id in &falsy {
        results.insert(super::result_key(res_id), falsy_default.clone());
    }
    Ok(records)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_bypass_marker_detection() {
        let mut context = Object::new();
        // the marker string bypasses (Python: `value is BYPASS_RESTRICTED_RENDERING`)
        context.insert("bypass_restricted_rendering".into(), v!("__opr_bypass_restricted_rendering__"));
        assert!(bypasses_restricted_rendering(&context));
        // a lookalike is not the sentinel: `is not` compares identity
        context.insert("bypass_restricted_rendering".into(), v!("BYPASS_RESTRICTED_RENDERING"));
        assert!(!bypasses_restricted_rendering(&context));
        // a missing key is `is not` too
        assert!(!bypasses_restricted_rendering(&Object::new()));
    }
}
