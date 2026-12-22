//! Port of `odoo/addons/account/models/company.py`: the shared helpers of the
//! unit — the dynamic-call plumbing (a recordset travels through a dynamic
//! call as ids, contract §13), the date helpers of `calendar` and
//! `tools.misc`, and the `_ref_vat` table of `res_partner.py` (imported at
//! company.py:15) (unit account-mdl-company_2).

use chrono::Datelike;

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// The dynamic-call plumbing (the conventions of the other account units).
// ---------------------------------------------------------------------------

/// `int(id)`: the database id of a saved record (an unsaved record is an
/// internal error, like passing a `NewId` through the SQL/RPC layer).
pub(crate) fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64()
        .ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// The record ids a dynamic-call value stands for (an id, a list of ids or a
/// falsy value).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, the RPC convention of the dynamic calls).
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

/// `self.ids` as the list of int `Value`s a domain leaf or an SQL parameter
/// carries.
pub(crate) fn ids_value_list(recs: &Records) -> OdooResult<Vec<Value>> {
    Ok(recs.int_ids()?.into_iter().map(Value::Int).collect())
}

/// The id of a many2one target as the `Value` a `set`/vals dict carries
/// (`False` for an empty recordset, like `record.id` in Python).
pub(crate) fn id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(Value::Int(db_id(id)?)),
        None => Ok(Value::Bool(false)),
    }
}

/// The recordset a dynamic-call value stands for (ids read back on the given
/// comodel, the RPC shape of a recordset; a falsy value gives an empty one).
pub(crate) fn recs_of_value(value: &Value, model: &Records, comodel: &str) -> Records {
    model.env().model(comodel).browse(ids_of_value(value))
}

/// The `Value` of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The `Value` a dynamic call returned, when it must carry one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset of a dynamic-call result that carries one.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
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

/// `await call` + [`ret_object`].
pub(crate) async fn call_object(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Object> {
    ret_object(recs.call(method, args, kwargs).await?, method)
}

/// Python `date.min` (`0001-01-01`): the sentinel of the lock-date helpers.
pub(crate) fn date_min() -> chrono::NaiveDate {
    chrono::NaiveDate::from_ymd_opt(1, 1, 1).expect("date.min is representable")
}

// ---------------------------------------------------------------------------
// `calendar.monthrange(year, month)[1]`: the number of days of a month.
// ---------------------------------------------------------------------------

/// The last day of `month` (1-12) of `year` — `calendar.monthrange`'s second
/// element, the only one the file uses.
pub(crate) fn month_days(year: i32, month: u32) -> u32 {
    let (next_year, next_month) = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
    chrono::NaiveDate::from_ymd_opt(next_year, next_month, 1)
        .and_then(|first| first.pred_opt())
        .map(|last| last.day())
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// `tools.misc.format_date(self.env, ...)` — the env resolution is the
// caller's job in the port, like in the other account units.
// ---------------------------------------------------------------------------

/// The `LangInfo` of the environment (`tools.misc.get_lang(self.env)`): the
/// context lang, then `en_US`, then the built-in `en_US` data.
pub(crate) async fn get_lang(recs: &Records) -> OdooResult<odoo_tools::misc::LangInfo> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(code) = recs.env().lang().await? {
        candidates.push(code);
    }
    candidates.push("en_US".to_string());
    for code in candidates {
        let data = call_object(&recs.model("res.lang"), "_get_data", &[], &vals! {"code": code}).await?;
        if let Some(info) = lang_info_of_data(&data) {
            return Ok(info);
        }
    }
    Ok(odoo_tools::misc::LangInfo::default_en_us())
}

/// The [`odoo_tools::misc::LangInfo`] of a `res.lang` data dict (`None` when
/// the record has no usable `code`).
fn lang_info_of_data(data: &Object) -> Option<odoo_tools::misc::LangInfo> {
    let field = |key: &str| data.get(key).map(Value::to_string);
    Some(odoo_tools::misc::LangInfo {
        id: data.get("id").and_then(Value::as_i64).unwrap_or(0),
        code: data.get("code")?.as_str()?.to_string(),
        date_format: field("date_format").unwrap_or_default(),
        time_format: field("time_format").unwrap_or_default(),
        decimal_point: field("decimal_point").unwrap_or_default(),
        thousands_sep: field("thousands_sep").unwrap_or_default(),
        grouping: field("grouping").unwrap_or_default(),
    })
}

/// `tools.misc.format_date(self.env, date)` (misc.py:843): the date in the
/// environment language's `date_format` (an empty string for a falsy date).
pub(crate) async fn format_date_value(recs: &Records, date: &Value) -> OdooResult<String> {
    let lang = get_lang(recs).await?;
    odoo_tools::misc::format_date(date, &lang, None)
}

// ---------------------------------------------------------------------------
// `_ref_vat` (`base/models/res_partner.py:62`, imported at company.py:15):
// the example VAT numbers of the localizations. The `_lt(...)` entries are
// written as their (English) source text.
// ---------------------------------------------------------------------------

/// The example VAT of a country code (lower-case), `None` when unknown.
pub(crate) fn ref_vat(country_code: &str) -> Option<&'static str> {
    REF_VAT.iter().find(|(code, _)| *code == country_code).map(|(_, value)| *value)
}

static REF_VAT: &[(&str, &str)] = &[
    ("al", "ALJ91402501L"),
    ("ar", "20055361682"),
    ("at", "ATU12345675"),
    ("au", "83 914 571 673"),
    ("be", "BE0477472701"),
    ("bg", "BG1234567892"),
    ("br", "either 11 digits for CPF or 14 characters for CNPJ"),
    ("ca", "123456782 or 123456782RT0001"),
    ("cr", "3101012009"),
    ("ch", "CHE-123.456.788 TVA or CHE-123.456.788 MWST or CHE-123.456.788 IVA"),
    ("cl", "76086428-5"),
    ("co", "213123432-1"),
    ("cy", "CY10259033P"),
    ("cz", "CZ12345679"),
    ("de", "DE123456788 or 12/345/67890"),
    ("dk", "DK12345674"),
    ("do", "1-01-85004-3 or 101850043"),
    ("ec", "1792060346001 or 1792060346"),
    ("ee", "EE123456780"),
    ("es", "ESA12345674"),
    ("fi", "FI12345671"),
    ("fr", "FR23334175221"),
    ("gb", "GB123456782 or XI123456782"),
    ("gr", "EL123456783"),
    ("hu", "HU12345676 or 12345678-1-11 or 8071592153"),
    ("hr", "HR01234567896"),
    ("id", "1234567890123456"),
    ("ie", "IE1234567FA"),
    ("il", "XXXXXXXXX [9 digits] and it should respect the Luhn algorithm checksum"),
    ("in", "12AAAAA1234AAZA"),
    ("is", "IS062199"),
    ("it", "IT12345670017"),
    ("jp", "T7000012050002"),
    ("kr", "123-45-67890 or 1234567890"),
    ("lt", "LT123456715"),
    ("lu", "LU12345613"),
    ("lv", "LV41234567891"),
    ("ma", "12345678"),
    ("mc", "FR53000004605"),
    ("me", "ME02655284"),
    ("mt", "MT12345634"),
    ("mx", "GODE561231GR8"),
    ("nl", "NL123456782B90"),
    ("no", "NO123456785"),
    ("nz", "49-098-576 or 49098576"),
    ("pe", "10XXXXXXXXY or 20XXXXXXXXY or 15XXXXXXXXY or 16XXXXXXXXY or 17XXXXXXXXY"),
    ("ph", "123-456-789-123"),
    ("pk", "1234567 or B594380 or 1234567-8 or 12345-1234567-8"),
    ("pl", "PL1234567883"),
    ("pt", "PT123456789"),
    ("ro", "RO1234567897 or 8001011234567 or 9000123456789"),
    ("rs", "RS101134702"),
    ("ru", "123456789047"),
    ("se", "SE123456789701"),
    ("si", "SI12345679"),
    ("sk", "SK2022749619"),
    ("sm", "SM24165"),
    ("th", "0123456789016 or 1234545678781 [13 digits]"),
    ("tr", "11111111111 (NIN) or 2222222222 (VKN)"),
    ("ua", "12345678 or UA12345678 (EDRPOU), 1234567890 (RNOPP) or 123456789012 (IPN)"),
    ("uy", "Example: '219999830019' (format: 12 digits, all numbers, valid check digit)"),
    ("uz", "123456789 (TIN) or 12345678901234 (PINFL)"),
    ("ve", "V-12345678-1, V123456781, V-12.345.678-1"),
    ("xi", "XI123456782"),
    ("sa", "310175397400003 [Fifteen digits, first and last digits should be \"3\"]"),
];
