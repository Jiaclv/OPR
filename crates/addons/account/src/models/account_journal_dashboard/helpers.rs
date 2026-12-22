//! The module-level helper and the small shared utilities of
//! `odoo/addons/account/models/account_journal_dashboard.py`
//! (unit account-mdl-account_journal_dashboard).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};

use odoo::prelude::*;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::RoundingMethod;
use odoo_tools::misc::{CurrencyInfo, LangInfo, format_ldml_datetime};

// ---------------------------------------------------------------------------
// `group_by_journal` (account_journal_dashboard.py:16-20)
// ---------------------------------------------------------------------------

/// `group_by_journal(vals_list)`: group query rows by their `journal_id`.
/// Python returns a `defaultdict(list)` keyed by the int ids of the SQL rows,
/// so a missing journal gives no rows; read the result through
/// [`grouped_rows`].
pub(crate) fn group_by_journal(vals_list: Vec<Object>) -> HashMap<i64, Vec<Object>> {
    let mut res: HashMap<i64, Vec<Object>> = HashMap::new();
    for vals in vals_list {
        let key = vals.get("journal_id").and_then(Value::as_i64).unwrap_or(0);
        res.entry(key).or_default().push(vals);
    }
    res
}

/// The rows of `group_by_journal` for one journal id (the Python
/// `defaultdict(list)` indexing: no row means no rows).
pub(crate) fn grouped_rows(map: &HashMap<i64, Vec<Object>>, journal_id: i64) -> Vec<Object> {
    map.get(&journal_id).cloned().unwrap_or_default()
}

// ---------------------------------------------------------------------------
// Record ids as `Value`s (a recordset cannot travel through a dynamic call,
// contract §13; SQL parameters need plain ids)
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` to the SQL layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `self.ids` as the list-of-int `Value` an SQL parameter carries
/// (`ANY(%s)`, rendered `ARRAY[...]` like psycopg2 renders a list).
pub(crate) fn ids_param(recs: &Records) -> OdooResult<Value> {
    Ok(Value::Array(
        recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
    ))
}

/// `tuple(self.ids)` as an SQL parameter (`IN %s`, rendered `(...)`
/// like psycopg2 renders a tuple).
pub(crate) fn ids_tuple_param(recs: &Records) -> OdooResult<Value> {
    Ok(Value::Tuple(
        recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>(),
    ))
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

/// The id of a one-record recordset as the `Value` a dynamic call carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_value(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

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

/// The dict a dynamic call returned (`json.dumps`-like shapes travel as
/// `Value::Object`).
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
        Ret::Value(value) => {
            let mut ids: Vec<Id> = Vec::new();
            match value {
                Value::Int(id) => ids.push(Id::Db(id)),
                items @ (Value::Array(_) | Value::Tuple(_)) => {
                    if let Some(items) = items.as_slice() {
                        ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
                    }
                }
                _ => {}
            }
            Ok(model.browse(ids))
        }
    }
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

/// `self.env.ref(xml_id)` (raising when the external id does not exist).
pub(crate) async fn env_ref(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    recs.env()
        .ref_(xml_id, true)
        .await?
        .ok_or_else(|| OdooError::missing(format!("No matching record found for external id '{xml_id}'")))
}

/// A date value read from a query row or a dynamic call (`False` / `None`
/// read as no date).
pub(crate) fn date_of_value(value: &Value) -> OdooResult<Option<chrono::NaiveDate>> {
    match value {
        Value::Null | Value::Bool(false) => Ok(None),
        value => value
            .as_date()
            .map(Some)
            .ok_or_else(|| OdooError::internal(format!("expected a date, got {}", value.py_repr()))),
    }
}

/// A float read from a query row, `0.0` for a falsy cell (the Python
/// `row['x'] or 0.0`).
pub(crate) fn float_or_zero(value: Option<&Value>) -> f64 {
    match value {
        Some(value) if value.is_truthy() => value.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

// ---------------------------------------------------------------------------
// Languages and formatting
// ---------------------------------------------------------------------------

/// The lang data of a code (`res.lang._get_data(code=...)`), as the dict the
/// base unit keeps.
async fn lang_data_of_code(recs: &Records, code: &str) -> OdooResult<Object> {
    let kwargs = vals! {"code": code};
    match recs.model("res.lang").call("_get_data", &[], &kwargs).await? {
        Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        _ => Ok(Object::new()),
    }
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

/// `tools.misc.get_lang(self.env)` (misc.py:1277): the language data of the
/// environment. The Python fallback chain (context lang, user lang, company
/// partner lang, then english or the first installed language) is reduced to
/// the context lang, then `en_US`, then the built-in `en_US` data, like the
/// base `res.lang` port.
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

/// `babel.dates.format_date(date, pattern, locale=locale)` (account_journal_dashboard.py:459,
/// 467, 567): the LDML pattern formatter of `odoo_tools`, with babel's
/// stand-alone month tokens (`L...`) mapped onto the format month tokens
/// (`M...`) and the calendar-year token (`Y`) onto `y` — without an embedded
/// CLDR database the month names are English, like every
/// `format_ldml_datetime` caller (see the status file).
pub(crate) fn babel_format_date(date: chrono::NaiveDate, pattern: &str, _locale: &str) -> String {
    let mut mapped = String::with_capacity(pattern.len());
    let chars: Vec<char> = pattern.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == 'L' {
            let mut n = 0usize;
            while i + n < chars.len() && chars[i + n] == 'L' {
                n += 1;
            }
            for _ in 0..n.min(4) {
                mapped.push('M');
            }
            i += n;
        } else if c == 'Y' {
            // babel 'Y' is the calendar year; the formatter knows 'y'
            let mut n = 0usize;
            while i + n < chars.len() && chars[i + n] == 'Y' {
                n += 1;
            }
            for _ in 0..n {
                mapped.push('y');
            }
            i += n;
        } else {
            mapped.push(c);
            i += 1;
        }
    }
    let dt = date.and_hms_opt(0, 0, 0).unwrap_or_default();
    format_ldml_datetime(dt, &mapped)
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
pub(crate) async fn format_lang_with_currency(
    recs: &Records,
    value: f64,
    currency: &Records,
) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    let info = currency_info_of(currency).await?;
    odoo_tools::misc::format_lang(
        &lang,
        value,
        2,
        true,
        None,
        Some(&info),
        RoundingMethod::HalfEven,
        "decimals",
    )
}

// ---------------------------------------------------------------------------
// JSON, randomness
// ---------------------------------------------------------------------------

/// `json.dumps(value)`.
pub(crate) fn json_dumps(value: &Value) -> OdooResult<String> {
    serde_json::to_string(&value.to_json())
        .map_err(|err| OdooError::internal(format!("cannot dump the value as JSON: {err}")))
}

/// The state of [`randint`] (Python uses the global `random` module).
static RANDOM_STATE: AtomicU64 = AtomicU64::new(0);

/// `random.randint(low, high)`: the sample-data jitter of the bank/cash
/// graphs (account_journal_dashboard.py:496). The `rand` crate is not in the
/// crate's dependency list, so a splitmix64 generator seeded from the clock
/// stands in for Python's global `random` module — the values are random
/// either way (see the status file).
pub(crate) fn randint(low: i64, high: i64) -> i64 {
    let mut state = RANDOM_STATE.load(Ordering::Relaxed);
    if state == 0 {
        state = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9E37_79B9_7F4A_7C15)
            | 1;
    }
    state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    RANDOM_STATE.store(state, Ordering::Relaxed);
    low + (z % ((high - low + 1) as u64)) as i64
}
