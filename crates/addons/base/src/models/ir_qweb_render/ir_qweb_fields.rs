//! Port of `odoo/addons/base/models/ir_qweb_fields.py` (unit base-ir-qweb-render).
//!
//! The QWeb field converters (`ir.qweb.field.*`): each Python class becomes a
//! zero-sized struct implementing [`ModelDef`], and every `value_to_html` is
//! split into
//!
//! * a `method!` wrapper (`@api.model`) that resolves the record-level data
//!   (the user language through `res.lang`, currencies through `res.currency`,
//!   ...), and
//! * a pure `*_to_html` core taking the resolved plain data ([`LangInfo`],
//!   [`CurrencyInfo`], ...), which carries the whole formatting logic and is
//!   unit-testable without a database -- the expected values come from
//!   `odoo/addons/base/tests/test_ir_qweb_fields.py`.
//!
//! STATUS: partial -- the gaps (recordset-valued arguments, the babel
//! timedelta formatter, dict-mutating ir.qweb helpers) are `todo!()` at their
//! call site and listed in `porting/status/base-ir-qweb-render.md`.

use std::sync::Arc;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::{float_is_zero, float_round, float_split_str, RoundingMethod};
use odoo_tools::image::{binary_to_image, image_data_uri};
use odoo_tools::mail::{dom_serialize, Dom, SAFE_ATTRS};
use odoo_tools::misc::{
    babel_locale_parse, format_decimalized_number, format_duration, format_ldml_datetime,
    html_escape, lang_format, posix_to_ldml, CurrencyInfo, LangInfo,
};
use odoo_tools::misc::format_date as misc_format_date;
use odoo_orm::fields_temporal::datetime_context_timestamp;

// _lt = LazyTranslate(__name__); the lazy translation strings are kept in
// English (the port's translations are data).
// _logger = logging.getLogger(__name__) -- no logging statement in this file.

/// Port of `nl2br(string)` (ir_qweb_fields.py:22): converts newlines to HTML
/// linebreaks in ``string`` after HTML-escaping it.
///
/// The Python version returns a `Markup`; the port returns the escaped HTML
/// as a plain `String` (every consumer embeds it into markup itself).
/// `escape_silent(None)` is `''`, so `string` may be null.
pub fn nl2br(string: &Value) -> String {
    let escaped = if string.is_null() { String::new() } else { html_escape(string) };
    escaped.replace('\n', "<br>\n")
}

/// Port of `nl2br_enclose(string, enclosure_tag='div')` (ir_qweb_fields.py:29):
/// like nl2br, but returns enclosed markup allowing to better manipulate
/// trusted and untrusted content. New lines added by use are trusted, other
/// content is escaped.
pub fn nl2br_enclose(string: &Value, enclosure_tag: &str) -> String {
    format!(
        "<{enclosure_tag}>{converted}</{enclosure_tag}>",
        enclosure_tag = enclosure_tag,
        converted = nl2br(string),
    )
}

/// `TIMEDELTA_UNITS` (ir_qweb_fields.py:601): `(unit, label, seconds_per_unit)`.
/// The lazy-translated labels are kept in English.
pub static TIMEDELTA_UNITS: [(&str, &str, i64); 7] = [
    ("year", "year", 3600 * 24 * 365),
    ("month", "month", 3600 * 24 * 30),
    ("week", "week", 3600 * 24 * 7),
    ("day", "day", 3600 * 24),
    ("hour", "hour", 3600),
    ("minute", "minute", 60),
    ("second", "second", 1),
];

//
// Shared helpers.
//

/// Extract a `Value` result from a dynamic model call (recordsets cross the
/// boundary as ids, like over RPC -- docs/ORM_DESIGN.md §14).
async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Null),
        Ret::Records(records) => Ok(Value::from(records.int_ids()?)),
    }
}

/// `bool(options.get(key))` on an options dict.
fn opt_truthy(options: &Object, key: &str) -> bool {
    options.get(key).map(Value::is_truthy).unwrap_or(false)
}

/// The result of `misc.get_lang(self.env)` (misc.py:1277), inlined because the
/// odoo-tools port of `get_lang` is itself a `todo!()`: it needs
/// `env['res.lang']` and `env.user`. Returns the `LangData`-shaped dict of the
/// chosen language (the `res.lang._get_data(code=...)` result).
async fn get_lang_data(recs: &Records) -> OdooResult<Object> {
    let lang_model = recs.model("res.lang");
    // langs = [code for code, _ in env['res.lang'].get_installed()]
    let installed = call_value(&lang_model, "get_installed", &[], &Object::new()).await?;
    let codes: Vec<String> = match &installed {
        Value::Array(pairs) => pairs
            .iter()
            .filter_map(|pair| pair.idx(0).and_then(Value::as_str).map(String::from))
            .collect(),
        _ => Vec::new(),
    };
    if codes.is_empty() {
        return Err(OdooError::internal("no language installed"));
    }
    // lang = 'en_US' if 'en_US' in langs else langs[0]
    let mut lang = if codes.iter().any(|code| code == "en_US") {
        "en_US".to_string()
    } else {
        codes[0].clone()
    };
    // `if lang_code and lang_code in langs` -- `render` passes no lang_code.
    // elif (context_lang := env.context.get('lang')) in langs: lang = context_lang
    let mut matched = false;
    if let Some(context_lang) = recs.env().context().get("lang").and_then(Value::as_str) {
        if codes.iter().any(|code| code == context_lang) {
            lang = context_lang.to_string();
            matched = true;
        }
    }
    if !matched {
        // elif (company_lang := env.user.with_context(lang='en_US')
        //       .company_id.partner_id.lang) in langs: lang = company_lang
        let user = recs.env().user().with_context(vals!({"lang": "en_US"}));
        let company_lang = user.recs("company_id").await?.recs("partner_id").await?.get("lang").await?;
        if let Some(company_lang) = company_lang.as_str() {
            if codes.iter().any(|code| code == company_lang) {
                lang = company_lang.to_string();
            }
        }
    }
    // return env['res.lang']._get_data(code=lang)
    let data = call_value(&lang_model, "_get_data", &[], &vals!({"code": lang})).await?;
    match data {
        Value::Object(data) => Ok(data),
        _ => Err(OdooError::internal("res.lang._get_data did not return a dict")),
    }
}

/// Build the [`LangInfo`] the formatting helpers take from the resolved
/// `res.lang` data (the odoo-tools convention: callers pass the `LangInfo`).
fn lang_info_from(data: &Object) -> OdooResult<LangInfo> {
    let opt_str = |key: &str| -> OdooResult<String> { Ok(data.opt_string(key)?.unwrap_or_default()) };
    Ok(LangInfo {
        id: data.opt_int("id")?.unwrap_or(0),
        code: opt_str("code")?,
        date_format: opt_str("date_format")?,
        time_format: opt_str("time_format")?,
        decimal_point: opt_str("decimal_point")?,
        thousands_sep: opt_str("thousands_sep")?,
        grouping: opt_str("grouping")?,
    })
}

/// `self.user_lang()` reduced to the [`LangInfo`] the pure cores take: the
/// same selection as [`get_lang_data`], without the extra `browse`.
async fn lang_info(recs: &Records) -> OdooResult<LangInfo> {
    lang_info_from(&get_lang_data(recs).await?)
}

/// Python's `divmod(a, b)` on floats: floor division and remainder ≥ 0.
fn py_divmod(a: f64, b: f64) -> (f64, f64) {
    let quotient = (a / b).floor();
    (quotient, a - quotient * b)
}

/// A required method argument (`TypeError` when missing, as in Python).
fn required<T: FromValue>(name: &str, value: Option<T>) -> OdooResult<T> {
    value.ok_or_else(|| OdooError::internal(format!("missing required argument: {name}")))
}

/// Merge the result of `super().get_available_options()` into a
/// `Value::Object` options dict.
fn options_from_super(ret: OdooResult<Ret>) -> OdooResult<Value> {
    match ret? {
        Ret::Value(options @ Value::Object(_)) => Ok(options),
        _ => Err(OdooError::internal("get_available_options must return a dict")),
    }
}

//
// The converter cores (pure formatting logic).
//

/// Core of `IrQwebFieldInteger.value_to_html` (ir_qweb_fields.py:197).
fn integer_to_html(value: f64, lang: &LangInfo, options: &Object) -> OdooResult<String> {
    if opt_truthy(options, "format_decimalized_number") {
        let precision = options.opt_int("precision_digits")?.unwrap_or(1);
        return Ok(format_decimalized_number(value, precision as i32));
    }
    // self.user_lang().format('%d', value, grouping=True)
    //     .replace('-', '-\N{ZERO WIDTH NO-BREAK SPACE}')
    Ok(lang_format(lang, "%d", value, true)?.replace('-', "-\u{FEFF}"))
}

/// Core of `IrQwebFieldFloat.value_to_html` (ir_qweb_fields.py:217), with the
/// `precision` already resolved (the method resolves the
/// `decimal_precision` option through `decimal.precision` and the default).
fn float_to_html(value: f64, precision: i64, min_precision: Option<i64>, lang: &LangInfo) -> OdooResult<String> {
    // We use the precision or the maximum of relevant decimal digits if it's lower
    let int_digits = if value != 0.0 { value.abs().log10().trunc() as i64 + 1 } else { 1 };
    let max_dec_digits = (14 - int_digits).max(0);
    let precision = precision.min(max_dec_digits);

    let mut fmt = format!("%.{precision}f");
    if let Some(min_precision) = min_precision {
        if min_precision < precision {
            let (_int_part, dec_part) = float_split_str(value, precision)?;
            let digits_count = dec_part.trim_end_matches('0').len() as i64;
            if digits_count < min_precision {
                fmt = format!("%.{min_precision}f");
            } else if digits_count < precision {
                fmt = format!("%.{digits_count}f");
            }
        }
    }

    let value = float_round(value, Some(precision), None, RoundingMethod::HalfUp)?;
    // self.user_lang().format(fmt, value, grouping=True)
    //     .replace('-', '-\N{ZERO WIDTH NO-BREAK SPACE}')
    Ok(lang_format(lang, &fmt, value, true)?.replace('-', "-\u{FEFF}"))
}

/// Core of `IrQwebFieldDate.value_to_html` (ir_qweb_fields.py:272):
/// `format_date(self.env, value, date_format=options.get('format'))` with the
/// `LangInfo` resolved by the method.
fn date_to_html(value: &Value, lang: &LangInfo, date_format: Option<&str>) -> OdooResult<String> {
    misc_format_date(value, lang, date_format)
}

/// Core of `IrQwebFieldDatetime.value_to_html` (ir_qweb_fields.py:294), on the
/// datetime already converted to the rendering timezone. The method resolves
/// the user language, parses the value and applies `tz_name` /
/// `Datetime.context_timestamp` like the Python version.
fn datetime_to_html(localized: NaiveDateTime, lang: &LangInfo, options: &Object) -> OdooResult<String> {
    let locale = babel_locale_parse(Some(&lang.code));
    let pattern = match options.get("format").and_then(Value::as_str) {
        Some(format) => format.to_string(),
        None => {
            // strftime_pattern from the lang's formats, then posix_to_ldml
            let strftime_pattern = if opt_truthy(options, "time_only") {
                lang.time_format.clone()
            } else if opt_truthy(options, "date_only") {
                lang.date_format.clone()
            } else {
                format!("{} {}", lang.date_format, lang.time_format)
            };
            posix_to_ldml(&strftime_pattern, &locale)?
        }
    };

    let pattern = if opt_truthy(options, "hide_seconds") {
        pattern.replace(":ss", "").replace(":s", "")
    } else {
        pattern
    };

    // babel.dates.format_time/format_date/format_datetime: the port formats
    // the localized wall time with the LDML pattern (see misc::format_ldml_datetime).
    Ok(format_ldml_datetime(localized, &pattern))
}

/// Core of `IrQwebFieldText.value_to_html` (ir_qweb_fields.py:340): escapes
/// the value and converts newlines to br.
fn text_to_html(value: &Value) -> String {
    if value.is_truthy() {
        nl2br(value)
    } else {
        String::new()
    }
}

/// Core of `IrQwebFieldSelection.value_to_html` (ir_qweb_fields.py:370).
fn selection_to_html(value: &Value, selection: &Object) -> OdooResult<String> {
    if !value.is_truthy() {
        return Ok(String::new());
    }
    // escape(options['selection'].get(value, value) or '')
    let label = selection.get(&value.to_string()).cloned().unwrap_or_else(|| value.clone());
    let label = if label.is_truthy() { label } else { Value::from("") };
    Ok(html_escape(&label))
}

/// Core of `IrQwebFieldMonetary.value_to_html` (ir_qweb_fields.py:528), with
/// the currency conversion already applied by the method.
fn monetary_to_html(
    value: f64,
    currency: &CurrencyInfo,
    lang: &LangInfo,
    decimal_places: i64,
    label_price: bool,
) -> OdooResult<String> {
    // fmt = "%.{0}f".format(options.get('decimal_places', display_currency.decimal_places))
    let fmt = format!("%.{decimal_places}f");

    let mut value = value;
    if float_is_zero(value, Some(decimal_places), None)? {
        value = 0.0;
    }

    // lang.format(fmt, display_currency.round(value), grouping=True)
    //     .replace(' ', '\N{NO-BREAK SPACE}').replace('-', '-\N{ZERO WIDTH NO-BREAK SPACE}')
    let formatted_amount = lang_format(lang, &fmt, currency.round(value)?, true)?
        .replace(' ', "\u{00A0}")
        .replace('-', "-\u{FEFF}");

    let (pre, post) = if currency.position == "before" {
        (format!("{}\u{00A0}", currency.symbol.as_deref().unwrap_or("")), String::new())
    } else {
        (String::new(), format!("\u{00A0}{}", currency.symbol.as_deref().unwrap_or("")))
    };

    if label_price && formatted_amount.contains(&lang.decimal_point) {
        let sep = &lang.decimal_point;
        let (integer_part, decimal_part) = formatted_amount
            .split_once(sep)
            .ok_or_else(|| OdooError::internal("the formatted amount has no decimal separator"))?;
        let integer_part = format!("{integer_part}{sep}");
        return Ok(format!(
            "{pre}<span class=\"oe_currency_value\">{integer_part}</span>\
             <span class=\"oe_currency_value\" style=\"font-size:0.5em\">{decimal_part}</span>{post}"
        ));
    }
    Ok(format!("{pre}<span class=\"oe_currency_value\">{formatted_amount}</span>{post}"))
}

/// Core of `IrQwebFieldTime.value_to_html` (ir_qweb_fields.py:639): display an
/// integer or fractional value as human-readable time (e.g. 1.5 as "1:30 AM").
/// The unit of this value is in hours, `0 <= value < 24`.
fn time_to_html(value: f64, lang: &LangInfo, pattern: &str) -> OdooResult<String> {
    if value < 0.0 {
        return Err(OdooError::internal(format!("The value ({value}) passed should be positive")));
    }
    let (hours, minutes) = py_divmod((value.abs() * 60.0).trunc(), 60.0);
    if hours > 23.0 {
        return Err(OdooError::internal("The hour must be between 0 and 23"));
    }
    let t = NaiveTime::from_hms_opt(hours as u32, minutes as u32, 0)
        .ok_or_else(|| OdooError::internal("The hour must be between 0 and 23"))?;

    let locale = babel_locale_parse(Some(&lang.code));
    // babel.dates.format_time(t, format=pattern, tzinfo=None, locale=locale):
    // named formats resolve through the lang's posix time format (the port's
    // `Locale` carries no CLDR database), other patterns are LDML.
    let pattern = match pattern {
        "short" => posix_to_ldml(&lang.time_format.replace(":%S", ""), &locale)?,
        "medium" => posix_to_ldml(&lang.time_format, &locale)?,
        other => other.to_string(),
    };
    // A `time` object has no date; the date tokens of the pattern would show
    // an arbitrary day (babel would raise) -- the anchors are irrelevant here.
    let anchor = NaiveDate::from_ymd_opt(2000, 1, 1).expect("valid anchor date").and_time(t);
    Ok(format_ldml_datetime(anchor, &pattern))
}

/// Core of `IrQwebFieldDuration.value_to_html` (ir_qweb_fields.py:700): the
/// common computation and the `digital` branch. The per-section
/// `babel.dates.format_timedelta` of the non-digital branch needs CLDR data
/// and is a `todo!()` at its call site.
fn duration_to_html(value: f64, options: &Object) -> OdooResult<String> {
    let unit_seconds = |name: &str| -> OdooResult<i64> {
        TIMEDELTA_UNITS
            .iter()
            .find(|(unit, _label, _secs)| *unit == name)
            .map(|(_unit, _label, secs)| *secs)
            .ok_or_else(|| OdooError::internal(format!("unknown duration unit: {name}")))
    };
    let factor = unit_seconds(options.get("unit").and_then(Value::as_str).unwrap_or("second"))? as f64;
    let mut round_to = unit_seconds(options.get("round").and_then(Value::as_str).unwrap_or("second"))? as f64;

    if opt_truthy(options, "digital") && round_to > 3600.0 {
        round_to = 3600.0;
    }

    // r = round((value * factor) / round_to) * round_to -- Python round(): half to even
    let mut r =
        float_round((value * factor) / round_to, None, Some(1.0), RoundingMethod::HalfEven)? * round_to;

    let mut sections: Vec<String> = Vec::new();
    let mut sign = "";
    if value < 0.0 {
        r = -r;
        sign = "-";
    }

    if opt_truthy(options, "digital") {
        for (_unit, _label, secs_per_unit) in TIMEDELTA_UNITS {
            if secs_per_unit > 3600 {
                continue;
            }
            let (v, rest) = py_divmod(r, secs_per_unit as f64);
            r = rest;
            if v == 0.0 && (secs_per_unit as f64 > factor || (secs_per_unit as f64) < round_to) {
                continue;
            }
            // sections.append(u"%02.0f" % int(round(v)))
            sections.push(format!("{:02}", v.round() as i64));
        }
        return Ok(format!("{sign}{}", sections.join(":")));
    }

    for (_unit, _label, secs_per_unit) in TIMEDELTA_UNITS {
        let (v, rest) = py_divmod(r, secs_per_unit as f64);
        r = rest;
        if v == 0.0 {
            continue;
        }
        // section = babel.dates.format_timedelta(v * secs_per_unit, granularity=round_to,
        //     add_direction=options.get('add_direction'), format=options.get('format', 'long'),
        //     threshold=1, locale=locale)
        let _ = (v, secs_per_unit);
        todo!("TODO(port): ir_qweb_fields.py:733 babel.dates.format_timedelta needs per-locale CLDR data (third-party lib babel)")
    }
    if !sign.is_empty() {
        sections.insert(0, sign.to_string());
    }
    Ok(sections.join(" "))
}

//
// The model definitions (`ir.qweb.field.*`).
//

/// `IrQwebField` (an `AbstractModel`): used to convert a t-field specification
/// into an output HTML field. `record_to_html` is the entry point of this
/// conversion from QWeb.
pub struct IrQwebField;

/// `IrQwebFieldInteger` -- `ir.qweb.field.integer`.
pub struct IrQwebFieldInteger;

/// `IrQwebFieldFloat` -- `ir.qweb.field.float`.
pub struct IrQwebFieldFloat;

/// `IrQwebFieldDate` -- `ir.qweb.field.date`.
pub struct IrQwebFieldDate;

/// `IrQwebFieldDatetime` -- `ir.qweb.field.datetime`.
pub struct IrQwebFieldDatetime;

/// `IrQwebFieldText` -- `ir.qweb.field.text`.
pub struct IrQwebFieldText;

/// `IrQwebFieldSelection` -- `ir.qweb.field.selection`.
pub struct IrQwebFieldSelection;

/// `IrQwebFieldMany2one` -- `ir.qweb.field.many2one`.
pub struct IrQwebFieldMany2one;

/// `IrQwebFieldMany2many` -- `ir.qweb.field.many2many`.
pub struct IrQwebFieldMany2many;

/// `IrQwebFieldOne2many` -- `ir.qweb.field.one2many`.
pub struct IrQwebFieldOne2many;

/// `IrQwebFieldHtml` -- `ir.qweb.field.html`.
pub struct IrQwebFieldHtml;

/// `IrQwebFieldImage` -- `ir.qweb.field.image`: the ``image`` widget rendering,
/// inserts a data:uri-using image tag in the document. May be overridden by
/// e.g. the website module to generate links instead.
pub struct IrQwebFieldImage;

/// `IrQwebFieldImage_Url` -- `ir.qweb.field.image_url`: the ``image_url``
/// widget rendering, inserts an image tag in the document.
#[allow(non_camel_case_types)]
pub struct IrQwebFieldImage_Url;

/// `IrQwebFieldMonetary` -- `ir.qweb.field.monetary`: has a mandatory option
/// ``display_currency`` only if field is not of type Monetary. The currency is
/// used for formatting *and rounding* of the float value.
pub struct IrQwebFieldMonetary;

/// `IrQwebFieldFloat_Time` -- `ir.qweb.field.float_time`: display integral or
/// fractional values as human-readable time spans (e.g. 1.5 as "01:30").
#[allow(non_camel_case_types)]
pub struct IrQwebFieldFloat_Time;

/// `IrQwebFieldTime` -- `ir.qweb.field.time`: display integer or fractional
/// value as human-readable time (e.g. 1.5 as "1:30 AM"), in hours.
pub struct IrQwebFieldTime;

/// `IrQwebFieldDuration` -- `ir.qweb.field.duration`: display integral or
/// fractional values as human-readable time spans (e.g. 1.5 as
/// "1 hour 30 minutes").
pub struct IrQwebFieldDuration;

/// `IrQwebFieldRelative` -- `ir.qweb.field.relative`.
pub struct IrQwebFieldRelative;

/// `IrQwebFieldBarcode` -- `ir.qweb.field.barcode`: the ``barcode`` widget
/// rendering, inserts a data:uri-using image tag in the document.
pub struct IrQwebFieldBarcode;

/// `IrQwebFieldContact` -- `ir.qweb.field.contact`.
pub struct IrQwebFieldContact;

/// `IrQwebFieldQweb` -- `ir.qweb.field.qweb`.
pub struct IrQwebFieldQweb;

impl ModelDef for IrQwebField {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.qweb.field").description("Qweb Field").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", field_get_available_options).model(),
            Method::new("attributes", field_attributes).model(),
            Method::new("value_to_html", field_value_to_html).model(),
            Method::new("record_to_html", field_record_to_html).model(),
            Method::new("user_lang", field_user_lang).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldInteger {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Integer").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", integer_get_available_options).model(),
            Method::new("value_to_html", integer_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldFloat {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Float").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", float_get_available_options).model(),
            Method::new("value_to_html", float_value_to_html).model(),
            Method::new("record_to_html", float_record_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldDate {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Date").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", date_get_available_options).model(),
            Method::new("value_to_html", date_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldDatetime {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Datetime").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", datetime_get_available_options).model(),
            Method::new("value_to_html", datetime_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldText {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Text").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("value_to_html", text_value_to_html).model(),
            Method::new("attributes", text_attributes).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldSelection {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Selection").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", selection_get_available_options).model(),
            Method::new("value_to_html", selection_value_to_html).model(),
            Method::new("record_to_html", selection_record_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldMany2one {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Many to One").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("value_to_html", many2one_value_to_html).model()]
    }
}

impl ModelDef for IrQwebFieldMany2many {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb field many2many").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("value_to_html", many2many_value_to_html).model()]
    }
}

impl ModelDef for IrQwebFieldOne2many {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb field one2many").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("value_to_html", one2many_value_to_html).model()]
    }
}

impl ModelDef for IrQwebFieldHtml {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field HTML").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_post_processing_att", html_post_processing_att).model(),
            Method::new("value_to_html", html_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldImage {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Image").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_src_data_b64", image_get_src_data_b64).model(),
            Method::new("value_to_html", image_value_to_html).model(),
        ]
    }
}

#[allow(non_camel_case_types)]
impl ModelDef for IrQwebFieldImage_Url {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field.image"]).description("Qweb Field Image").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("value_to_html", image_url_value_to_html).model()]
    }
}

impl ModelDef for IrQwebFieldMonetary {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Monetary").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", monetary_get_available_options).model(),
            Method::new("value_to_html", monetary_value_to_html).model(),
            Method::new("record_to_html", monetary_record_to_html).model(),
        ]
    }
}

#[allow(non_camel_case_types)]
impl ModelDef for IrQwebFieldFloat_Time {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Float Time").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("value_to_html", float_time_value_to_html).model()]
    }
}

impl ModelDef for IrQwebFieldTime {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("QWeb Field Time").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("value_to_html", time_value_to_html).model()]
    }
}

impl ModelDef for IrQwebFieldDuration {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Duration").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", duration_get_available_options).model(),
            Method::new("value_to_html", duration_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldRelative {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Relative").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", relative_get_available_options).model(),
            Method::new("value_to_html", relative_value_to_html).model(),
            Method::new("record_to_html", relative_record_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldBarcode {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field"]).description("Qweb Field Barcode").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", barcode_get_available_options).model(),
            Method::new("value_to_html", barcode_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldContact {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field.many2one"]).description("Qweb Field Contact").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("get_available_options", contact_get_available_options).model(),
            Method::new("value_to_html", contact_value_to_html).model(),
        ]
    }
}

impl ModelDef for IrQwebFieldQweb {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field.many2one"]).description("Qweb Field qweb").abstract_()
    }
    fn methods(&self) -> Vec<Method> {
        vec![Method::new("record_to_html", qweb_record_to_html).model()]
    }
}

//
// The methods (`@api.model`), in the order of the Python file.
//

method! {
    /// `get_available_options()` -- get the available option informations.
    /// Returns a dict mapping option names to their settings (type, string,
    /// description, required, params, default_value).
    async fn field_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Value::object().into())
    }
}

method! {
    /// `attributes(record, field_name, options, values=None)` -- generates the
    /// metadata attributes (prefixed by ``data-oe-``) for the root node of the
    /// field conversion: model, id, field, type, translate, readonly,
    /// expression.
    async fn field_attributes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record` is a recordset argument (record._fields, record._name,
        // record.id): the qweb engine (unit base-ir-qweb) must define how a
        // record is passed to a converter method before this can be ported.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:129 `record` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the record protocol")
    }
}

method! {
    /// `value_to_html(value, options=None)` -- converts a single value to its
    /// HTML version/output.
    async fn field_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = p.get("value", Value::Null)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = (recs, options);
        // if value is None or value is False: return ''
        if value.is_null() || value == Value::Bool(false) {
            return Ok(Value::from("").into());
        }
        // if isinstance(value, (bytes, BinaryValue)): value = value.decode()
        let value = match &value {
            Value::Binary(bytes) => Value::from(String::from_utf8_lossy(bytes).to_string()),
            value => value.clone(),
        };
        // return escape(value)
        Ok(Value::from(html_escape(&value)).into())
    }
}

method! {
    /// `record_to_html(record, field_name, options)` -- converts the specified
    /// field of the ``record`` to HTML.
    async fn field_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record` is a recordset argument (record[field_name] with the
        // record's env): same protocol gap as `attributes`.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:165 `record` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the record protocol")
    }
}

method! {
    /// `user_lang()` -- fetches the res.lang record corresponding to the
    /// language code stored in the user's context.
    async fn field_user_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: return self.env['res.lang'].browse(get_lang(self.env).id)
        // (misc.get_lang is inlined in `get_lang_data`).
        let data = get_lang_data(recs).await?;
        let id = data
            .opt_int("id")?
            .ok_or_else(|| OdooError::internal("res.lang._get_data returned no id"))?;
        Ok(recs.model("res.lang").browse(vec![Id::Db(id)]).into())
    }
}

method! {
    /// `IrQwebFieldInteger.get_available_options()`.
    async fn integer_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert(
            "format_decimalized_number",
            v!({"type": "boolean", "string": "Decimalized number"}),
        );
        options.insert(
            "precision_digits",
            v!({"type": "integer", "string": "Precision Digits"}),
        );
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldInteger.value_to_html(value, options)`.
    async fn integer_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let lang = lang_info(recs).await?;
        let value = value.to_f64().ok_or_else(|| {
            OdooError::internal(format!("expected a number, got {}", value.type_name()))
        })?;
        Ok(Value::from(integer_to_html(value, &lang, &options)?).into())
    }
}

method! {
    /// `IrQwebFieldFloat.get_available_options()`.
    async fn float_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert("precision", v!({"type": "integer", "string": "Rounding precision"}));
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldFloat.value_to_html(value, options)`.
    async fn float_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let value = value.to_f64().ok_or_else(|| {
            OdooError::internal(format!("expected a number, got {}", value.type_name()))
        })?;
        let mut min_precision = options.opt_int("min_precision")?;
        let precision: i64 = if options.contains_key("decimal_precision") {
            // precision = self.env['decimal.precision'].precision_get(options['decimal_precision'])
            let application = options.get("decimal_precision").and_then(Value::as_str).unwrap_or("");
            call_value(&recs.model("decimal.precision"), "precision_get", &[Value::from(application)], &Object::new())
                .await?
                .to_i64()
                .ok_or_else(|| OdooError::internal("decimal.precision.precision_get did not return a number"))?
        } else if options.get("precision").map(|v| v.is_null()).unwrap_or(true) {
            // We display maximum 6 decimal digits
            if min_precision.is_none() {
                min_precision = Some(1);
            }
            6
        } else {
            options.int("precision")?
        };
        let lang = lang_info(recs).await?;
        Ok(Value::from(float_to_html(value, precision, min_precision, &lang)?).into())
    }
}

method! {
    /// `IrQwebFieldFloat.record_to_html(record, field_name, options)` -- adds
    /// the field's `precision` / `min_precision` before the base conversion.
    async fn float_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record` is a recordset argument (record._fields[field_name],
        // field.get_digits(record.env)): same protocol gap as the base
        // `record_to_html`.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:247 `record` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the record protocol")
    }
}

method! {
    /// `IrQwebFieldDate.get_available_options()`.
    async fn date_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert("format", v!({"type": "string", "string": "Date format"}));
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldDate.value_to_html(value, options)`:
    /// `format_date(self.env, value, date_format=options.get('format'))`.
    async fn date_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let lang = lang_info(recs).await?;
        Ok(Value::from(date_to_html(&value, &lang, options.opt_str("format")?)?).into())
    }
}

method! {
    /// `IrQwebFieldDatetime.get_available_options()`.
    async fn datetime_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert("format", v!({"type": "string", "string": "Pattern to format"}));
        options.insert("tz_name", v!({"type": "char", "string": "Optional timezone name"}));
        options.insert("time_only", v!({"type": "boolean", "string": "Display only the time"}));
        options.insert("hide_seconds", v!({"type": "boolean", "string": "Hide seconds"}));
        options.insert("date_only", v!({"type": "boolean", "string": "Display only the date"}));
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldDatetime.value_to_html(value, options)`.
    async fn datetime_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        // if not value: return ''
        if !value.is_truthy() {
            return Ok(Value::from("").into());
        }
        let lang = lang_info(recs).await?;
        // if isinstance(value, str): value = fields.Datetime.from_string(value)
        let timestamp: NaiveDateTime = match &value {
            Value::Datetime(dt) => *dt,
            Value::Str(text) => odoo::value::parse_datetime(text).ok_or_else(|| {
                OdooError::internal(format!("time data {text:?} does not match format %Y-%m-%d %H:%M:%S"))
            })?,
            other => {
                return Err(OdooError::internal(format!(
                    "expected a datetime, got {}",
                    other.type_name()
                )))
            }
        };
        // if options.get('tz_name'): self = self.with_context(tz=options['tz_name'])
        // value = fields.Datetime.context_timestamp(self, value)
        let recs = match options.opt_str("tz_name")? {
            Some(tz_name) => recs.with_context(vals!({"tz": tz_name})),
            None => recs.clone(),
        };
        let localized = datetime_context_timestamp(&recs, timestamp).await?.naive_local();
        Ok(Value::from(datetime_to_html(localized, &lang, &options)?).into())
    }
}

method! {
    /// `IrQwebFieldText.value_to_html(value, options)` -- escapes the value and
    /// converts newlines to br.
    async fn text_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = (recs, options);
        Ok(Value::from(text_to_html(&value)).into())
    }
}

method! {
    /// `IrQwebFieldText.attributes(record, field_name, options, values=None)`:
    /// the base attributes plus ``dir="auto"``.
    async fn text_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let value = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value,
            _ => Value::object(),
        };
        if !matches!(value, Value::Object(_)) {
            return Err(OdooError::internal("attributes must return a dict"));
        }
        let mut attrs = value;
        attrs.insert("dir", Value::from("auto"));
        Ok(attrs.into())
    }
}

method! {
    /// `IrQwebFieldSelection.get_available_options()`. (The Python source
    /// assigns the ``selection`` option twice; the second assignment wins, and
    /// both are kept here.)
    async fn selection_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert(
            "selection",
            v!({"type": "selection", "string": "Selection", "description": "By default the widget uses the field information", "required": true}),
        );
        options.insert(
            "selection",
            v!({"type": "json", "string": "Json", "description": "By default the widget uses the field information", "required": true}),
        );
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldSelection.value_to_html(value, options)`.
    async fn selection_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = recs;
        let selection = options
            .object("selection")
            .map_err(|_| OdooError::internal("the selection option is required"))?
            .clone();
        Ok(Value::from(selection_to_html(&value, &selection)?).into())
    }
}

method! {
    /// `IrQwebFieldSelection.record_to_html(record, field_name, options)` --
    /// adds the field's selection description before the base conversion.
    async fn selection_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record` is a recordset argument (record._fields[field_name]
        // .get_description(self.env)): same protocol gap as the base
        // `record_to_html`.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:376 `record` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the record protocol")
    }
}

method! {
    /// `IrQwebFieldMany2one.value_to_html(value, options)` -- value is a
    /// many2one recordset; renders its display name.
    async fn many2one_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `value` is a recordset (value.sudo().display_name): the qweb engine
        // (unit base-ir-qweb) must define how the comodel of the value is
        // passed before this can be ported.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:388 `value` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the comodel protocol")
    }
}

method! {
    /// `IrQwebFieldMany2many.value_to_html(value, options)` -- value is a
    /// many2many recordset; renders the display names joined by ", ".
    async fn many2many_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `value` is a recordset: same comodel protocol gap as many2one.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:403 `value` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the comodel protocol")
    }
}

method! {
    /// `IrQwebFieldOne2many.value_to_html(value, options)` -- value is a
    /// one2many recordset; renders the display names joined by ", ".
    async fn one2many_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `value` is a recordset: same comodel protocol gap as many2one.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:416 `value` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the comodel protocol")
    }
}

method! {
    /// `IrQwebFieldHtml._post_processing_att(tag, attrib)` -- removes the
    /// translate suffixes and applies `ir.qweb`'s attribute post-processing.
    async fn html_post_processing_att(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python mutates `attrib` through
        // env['ir.qweb']._remove_translate_suffix(attrib) (renames
        // "key.translate" to "key") and then calls
        // env['ir.qweb']._post_processing_att(tag, attrib) -- both are methods
        // of ir.qweb (unit base-ir-qweb), and the first one mutates the caller
        // dict, which a dynamic call cannot do. The engine must expose
        // immutable variants before this can be ported.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:428 uses ir.qweb._remove_translate_suffix (mutates the dict) and ir.qweb._post_processing_att (unit base-ir-qweb)")
    }
}

method! {
    /// `IrQwebFieldHtml.value_to_html(value, options)` -- wrap value inside a
    /// body, parse it as HTML and use post processing for all nodes with
    /// attributes.
    async fn html_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = options;
        let value = value.to_string();
        // wrap value inside a body and parse it as HTML
        let mut dom = Dom::parse_html(&format!("<body>{value}</body>"), true);
        let body = dom
            .find_element_child(dom.root(), "body")
            .ok_or_else(|| OdooError::internal("the parsed document has no body element"))?;
        // use pos processing for all nodes with attributes
        for element in dom.iter_elements(body) {
            let attrib: Object = match dom.attrs(element) {
                Some(attrs) if !attrs.is_empty() => {
                    attrs.iter().map(|(k, v)| (k.clone(), Value::from(v))).collect()
                }
                _ => continue,
            };
            // attrib = self._post_processing_att(element.tag, attrib)
            let tag = dom.tag(element).unwrap_or_default().to_string();
            let processed = match recs
                .call("_post_processing_att", &[Value::from(tag), Value::Object(attrib)], &Object::new())
                .await?
            {
                Ret::Value(Value::Object(attrib)) => attrib,
                _ => return Err(OdooError::internal("_post_processing_att must return a dict")),
            };
            dom.clear_attrs(element);
            for (key, value) in &processed {
                dom.set_attr(element, key, Some(&value.to_string()));
            }
        }
        // return Markup(etree.tostring(body, encoding='unicode', method='html')[6:-7])
        let serialized = dom_serialize(&dom, body, "html");
        let inner = serialized
            .get(6..serialized.len().saturating_sub(7))
            .ok_or_else(|| OdooError::internal("the serialized body is too short"))?
            .to_string();
        Ok(Value::from(inner).into())
    }
}

method! {
    /// `IrQwebFieldImage._get_src_data_b64(value, options)` -- the data: URI of
    /// the image, validating the content like PIL does.
    async fn image_get_src_data_b64(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = options;
        // if not isinstance(value, BinaryValue): value = BinaryBytes(value)
        let bytes: Vec<u8> = match &value {
            Value::Binary(bytes) => bytes.clone(),
            // BinaryBytes(base64 str): the wire format of binary fields
            Value::Str(text) => match Value::from_base64(text)? {
                Value::Binary(bytes) => bytes,
                _ => return Err(OdooError::internal("the base64 value did not decode to bytes")),
            },
            other => {
                return Err(OdooError::internal(format!(
                    "expected binary, got {}",
                    other.type_name()
                )))
            }
        };
        // if not value: return ""
        if bytes.is_empty() {
            return Ok(Value::from("").into());
        }
        let mimetype = odoo_tools::mimetypes::guess_mimetype(&bytes, "application/octet-stream");
        if mimetype == "image/webp" {
            // return self.env["ir.qweb"]._get_converted_image_data_uri(value)
            let data_uri = call_value(
                &recs.model("ir.qweb"),
                "_get_converted_image_data_uri",
                &[Value::binary(bytes)],
                &Object::new(),
            )
            .await?;
            return Ok(data_uri.into());
        } else if mimetype != "image/svg+xml" {
            // image = binary_to_image(value); image.verify();
            // mimetype = Image.MIME[image.format]
            if binary_to_image(&bytes).is_err() {
                if mimetype.starts_with("image/") {
                    // except Exception: raise ValueError("Invalid image content")
                    return Err(OdooError::internal("Invalid image content"));
                }
                // except OSError: raise ValueError("Non-image binary fields can not be converted to HTML")
                return Err(OdooError::internal("Non-image binary fields can not be converted to HTML"));
            }
        }
        // return image_data_uri(value)
        Ok(Value::from(image_data_uri(&bytes)).into())
    }
}

method! {
    /// `IrQwebFieldImage.value_to_html(value, options)`.
    async fn image_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let src = match recs
            .call("_get_src_data_b64", &[value], &vals!({"options": Value::Object(options)}))
            .await?
        {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_get_src_data_b64 must return a string")),
        };
        // return Markup('<img src="%s">') % self._get_src_data_b64(value, options)
        Ok(Value::from(format!("<img src=\"{}\">", src.to_string())).into())
    }
}

method! {
    /// `IrQwebFieldImage_Url.value_to_html(value, options)`.
    async fn image_url_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = (recs, options);
        // return Markup('<img src="%s">') % (value)
        Ok(Value::from(format!("<img src=\"{}\">", value.to_string())).into())
    }
}

method! {
    /// `IrQwebFieldMonetary.get_available_options()`.
    async fn monetary_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert(
            "from_currency",
            v!({"type": "model", "params": "res.currency", "string": "Original currency"}),
        );
        options.insert(
            "display_currency",
            v!({"type": "model", "params": "res.currency", "string": "Display currency", "required": "value_to_html"}),
        );
        options.insert(
            "date",
            v!({"type": "date", "string": "Date", "description": "Date used for the original currency (only used for t-out). by default use the current date."}),
        );
        options.insert(
            "company_id",
            v!({"type": "model", "params": "res.company", "string": "Company", "description": "Company used for the original currency (only used for t-out). By default use the user company"}),
        );
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldMonetary.value_to_html(value, options)` -- the
    /// ``display_currency`` option holds the ids of a res.currency recordset
    /// (recordsets cross method arguments as ids in the port), falling back on
    /// the company currency; the ``from_currency`` conversion is applied
    /// through `res.currency._convert` before formatting.
    async fn monetary_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        // display_currency = options.get('display_currency') or self.env.company.currency_id
        let display_currency: Records = match options.get("display_currency").filter(|v| v.is_truthy()) {
            Some(ids) => {
                let id = ids.to_id().ok_or_else(|| {
                    OdooError::internal("the display_currency option must be a res.currency id")
                })?;
                recs.env().model("res.currency").browse(vec![Id::Db(id)])
            }
            None => recs.env().company().await?.recs("currency_id").await?,
        };

        // if not isinstance(value, (int, float)): raise ValueError(...)
        if !value.is_number() {
            return Err(OdooError::internal("The value send to monetary field is not a number."));
        }
        let mut value = value.to_f64().expect("checked is_number above");

        let currency_decimal_places = display_currency
            .get("decimal_places")
            .await?
            .to_i64()
            .ok_or_else(|| OdooError::internal("res.currency.decimal_places is not a number"))?;
        let decimal_places = options.opt_int("decimal_places")?.unwrap_or(currency_decimal_places);

        // if options.get('from_currency'): value = options['from_currency']._convert(
        //     value, display_currency, company, date)
        if let Some(from_currency_ids) = options.get("from_currency").filter(|v| v.is_truthy()) {
            let date = options.get("date").cloned().unwrap_or(Value::Null);
            let company: Records = match options.get("company_id").filter(|v| v.is_truthy()) {
                Some(company_id) => {
                    let id = company_id.to_id().ok_or_else(|| {
                        OdooError::internal("the company_id option must be a res.company id")
                    })?;
                    recs.env().model("res.company").browse(vec![Id::Db(id)])
                }
                None => recs.env().company().await?,
            };
            let from_currency = recs
                .env()
                .model("res.currency")
                .browse(from_currency_ids.to_ids().ok_or_else(|| {
                    OdooError::internal("the from_currency option must be res.currency ids")
                })?);
            let args: Vec<Value> = vec![
                Value::from(value),
                Value::from(display_currency.int_ids()?),
                Value::from(company.int_ids()?),
                date,
            ];
            value = call_value(&from_currency, "_convert", &args, &Object::new())
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("res.currency._convert did not return a number"))?;
        }

        let symbol = display_currency.get("symbol").await?.as_str().map(String::from).filter(|s| !s.is_empty());
        let currency = CurrencyInfo {
            symbol,
            position: display_currency.get("position").await?.to_string(),
            decimal_places: currency_decimal_places as i32,
        };
        let lang = lang_info(recs).await?;
        let label_price = opt_truthy(&options, "label_price");
        Ok(Value::from(monetary_to_html(value, &currency, &lang, decimal_places, label_price)?).into())
    }
}

method! {
    /// `IrQwebFieldMonetary.record_to_html(record, field_name, options)` --
    /// resolves the display currency from the record's monetary/currency
    /// fields before the base conversion.
    async fn monetary_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record` is a recordset argument (record._fields[field_name],
        // field.get_currency_field(record), record[...]): same protocol gap as
        // the base `record_to_html`.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:572 `record` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the record protocol")
    }
}

method! {
    /// `IrQwebFieldFloat_Time.value_to_html(value, options)` -- display
    /// integral or fractional values as human-readable time spans
    /// (e.g. 1.5 as "01:30").
    async fn float_time_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = (recs, options);
        let value = value.to_f64().ok_or_else(|| {
            OdooError::internal(format!("expected a number, got {}", value.type_name()))
        })?;
        Ok(Value::from(format_duration(value)).into())
    }
}

method! {
    /// `IrQwebFieldTime.value_to_html(value, options)` -- display an integer or
    /// fractional value (in hours) as human-readable time.
    async fn time_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let value = value.to_f64().ok_or_else(|| {
            OdooError::internal(format!("expected a number, got {}", value.type_name()))
        })?;
        let lang = lang_info(recs).await?;
        let pattern = options.opt_str("format")?.unwrap_or("short");
        Ok(Value::from(time_to_html(value, &lang, pattern)?).into())
    }
}

method! {
    /// `IrQwebFieldDuration.get_available_options()`.
    async fn duration_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        let unit = Value::from(
            TIMEDELTA_UNITS
                .iter()
                .map(|(value, label, _ratio)| v!([*value, *label]))
                .collect::<Vec<_>>(),
        );
        options.insert(
            "digital",
            v!({"type": "boolean", "string": "Digital formatting"}),
        );
        options.insert(
            "unit",
            v!({"type": "selection", "params": unit.clone(), "string": "Date unit", "description": "Date unit used for comparison and formatting", "default_value": "second", "required": true}),
        );
        options.insert(
            "round",
            v!({"type": "selection", "params": unit, "string": "Rounding unit", "description": "Date unit used for the rounding. The value must be smaller than 'hour' if you use the digital formatting.", "default_value": "second"}),
        );
        options.insert(
            "format",
            v!({"type": "selection", "params": v!([v!(["long", "Long"]), v!(["short", "Short"]), v!(["narrow", "Narrow"])]), "string": "Format", "description": "Formatting: long, short, narrow (not used for digital)", "default_value": "long"}),
        );
        options.insert(
            "add_direction",
            v!({"type": "boolean", "string": "Add direction", "description": "Add directional information (not used for digital)"}),
        );
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldDuration.value_to_html(value, options)` -- display integral
    /// or fractional values as human-readable time spans.
    async fn duration_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        // locale = babel_locale_parse(self.user_lang().code) -- only used by
        // the non-digital (babel) branch, which is a `todo!()` for now.
        let _ = lang_info(recs).await?;
        let value = value.to_f64().ok_or_else(|| {
            OdooError::internal(format!("expected a number, got {}", value.type_name()))
        })?;
        Ok(Value::from(duration_to_html(value, &options)?).into())
    }
}

method! {
    /// `IrQwebFieldRelative.get_available_options()`.
    async fn relative_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert(
            "now",
            v!({"type": "datetime", "string": "Reference date", "description": "Date to compare with the field value, by default use the current date."}),
        );
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldRelative.value_to_html(value, options)` -- value should be a
    /// naive datetime in UTC, `options['now']` the reference.
    async fn relative_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let _ = recs;
        // locale = babel_locale_parse(self.user_lang().code)
        // if isinstance(value, str): value = fields.Datetime.from_string(value)
        let _value = match &value {
            Value::Datetime(dt) => *dt,
            Value::Str(text) => odoo::value::parse_datetime(text).ok_or_else(|| {
                OdooError::internal(format!("time data {text:?} does not match format %Y-%m-%d %H:%M:%S"))
            })?,
            other => {
                return Err(OdooError::internal(format!(
                    "expected a datetime, got {}",
                    other.type_name()
                )))
            }
        };
        // reference = fields.Datetime.from_string(options['now'])
        let now = options
            .opt_str("now")?
            .and_then(odoo::value::parse_datetime)
            .ok_or_else(|| OdooError::internal("the now option must be a datetime string"))?;
        let _ = now;
        // return babel.dates.format_timedelta(value - reference, add_direction=True, locale=locale)
        todo!("TODO(port): ir_qweb_fields.py:783 babel.dates.format_timedelta needs per-locale CLDR data (third-party lib babel)")
    }
}

method! {
    /// `IrQwebFieldRelative.record_to_html(record, field_name, options)` --
    /// defaults ``now`` to the field's `now()` before the base conversion.
    async fn relative_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record` is a recordset argument (record._fields[field_name].now()):
        // same protocol gap as the base `record_to_html`.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:786 `record` is a recordset argument; the qweb engine (unit base-ir-qweb) must define the record protocol")
    }
}

method! {
    /// `IrQwebFieldBarcode.get_available_options()`.
    async fn barcode_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        options.insert(
            "symbology",
            v!({"type": "string", "string": "Barcode symbology", "description": "Barcode type, eg: UPCA, EAN13, Code128", "default_value": "Code128"}),
        );
        options.insert("width", v!({"type": "integer", "string": "Width", "default_value": 600}));
        options.insert("height", v!({"type": "integer", "string": "Height", "default_value": 100}));
        options.insert(
            "humanreadable",
            v!({"type": "integer", "string": "Human Readable", "default_value": 0}),
        );
        options.insert("quiet", v!({"type": "integer", "string": "Quiet", "default_value": 1}));
        options.insert("mask", v!({"type": "string", "string": "Mask", "default_value": ""}));
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldBarcode.value_to_html(value, options=None)` -- the
    /// ``barcode`` widget rendering, inserts a data:uri-using image tag in the
    /// document.
    async fn barcode_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = required("value", p.opt("value")?)?;
        let options: Object = p.get("options", Object::new())?;
        p.done()?;
        let value = value.to_string();
        // if not value: return ''
        if value.is_empty() {
            return Ok(Value::from("").into());
        }
        // if not bool(re.match(r'^[\x00-\x7F]+$', value)): return nl2br(value)
        if !value.is_ascii() {
            return Ok(Value::from(nl2br(&Value::from(value))).into());
        }
        let barcode_symbology = options.opt_str("symbology")?.unwrap_or("Code128");
        let mut barcode_kwargs = Object::new();
        for key in ["width", "height", "humanreadable", "quiet", "mask"] {
            if let Some(option) = options.get(key) {
                barcode_kwargs.insert(key.to_string(), option.clone());
            }
        }
        // barcode = self.env['ir.actions.report'].barcode(
        //     barcode_symbology, value, **{...})
        let barcode = call_value(
            &recs.model("ir.actions.report"),
            "barcode",
            &[Value::from(barcode_symbology), Value::from(value.clone())],
            &barcode_kwargs,
        )
        .await?;
        let barcode_bytes = match barcode {
            Value::Binary(bytes) => bytes,
            Value::Str(text) => match Value::from_base64(&text)? {
                Value::Binary(bytes) => bytes,
                _ => return Err(OdooError::internal("the barcode did not decode to bytes")),
            },
            other => {
                return Err(OdooError::internal(format!(
                    "expected the barcode as bytes, got {}",
                    other.type_name()
                )))
            }
        };
        // img_element = html.Element('img')
        // for k, v in options.items():
        //     if k.startswith('img_') and k[4:] in safe_attrs: img_element.set(k[4:], v)
        let mut img_attrs = Value::object();
        for (key, option) in &options {
            if let Some(name) = key.strip_prefix("img_") {
                if SAFE_ATTRS.contains(name) {
                    img_attrs.insert(name, option.clone());
                }
            }
        }
        // if not img_element.get('alt'): img_element.set('alt', _('Barcode %s', value))
        if !img_attrs.get("alt").map(Value::is_truthy).unwrap_or(false) {
            img_attrs.insert("alt", Value::from(format!("Barcode {value}")));
        }
        // img_element.set('src', image_data_uri(barcode))
        img_attrs.insert("src", Value::from(image_data_uri(&barcode_bytes)));
        // return Markup(html.tostring(img_element, encoding='unicode'))
        let img_attrs = img_attrs.as_object().expect("object just built");
        let mut img = String::from("<img");
        for (key, value) in img_attrs {
            img.push_str(&format!(" {key}=\"{}\"", html_escape(value)));
        }
        img.push('>');
        Ok(Value::from(img).into())
    }
}

method! {
    /// `IrQwebFieldContact.get_available_options()`.
    async fn contact_get_available_options(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut options = options_from_super(cx.call_super(recs, args, kwargs).await)?;
        let contact_fields = v!([
            v!({"field_name": "name", "label": "Name", "default": true}),
            v!({"field_name": "address", "label": "Address", "default": true}),
            v!({"field_name": "phone", "label": "Phone", "default": true}),
            v!({"field_name": "email", "label": "Email", "default": true}),
            v!({"field_name": "vat", "label": "VAT"}),
        ]);
        let separator_params = v!({
            "type": "selection",
            "selection": v!([v!([" ", "Space"]), v!([",", "Comma"]), v!(["-", "Dash"]), v!(["|", "Vertical bar"]), v!(["/", "Slash"])]),
            "placeholder": "Linebreak",
        });
        options.insert(
            "fields",
            v!({"type": "array", "params": v!({"type": "selection", "params": contact_fields}), "string": "Displayed fields", "description": "List of contact fields to display in the widget", "default_value": v!(["name", "address", "phone", "email"])}),
        );
        options.insert(
            "separator",
            v!({"type": "selection", "params": separator_params, "string": "Address separator", "description": "Separator use to split the address from the display_name.", "default_value": false}),
        );
        options.insert(
            "no_marker",
            v!({"type": "boolean", "string": "Hide badges", "description": "Don't display the font awesome marker"}),
        );
        options.insert(
            "no_tag_br",
            v!({"type": "boolean", "string": "Use comma", "description": "Use comma instead of the <br> tag to display the address"}),
        );
        options.insert(
            "phone_icons",
            v!({"type": "boolean", "string": "Display phone icons", "description": "Display the phone icons even if no_marker is True"}),
        );
        options.insert(
            "country_image",
            v!({"type": "boolean", "string": "Display country image", "description": "Display the country image if the field is present on the record"}),
        );
        Ok(options.into())
    }
}

method! {
    /// `IrQwebFieldContact.value_to_html(value, options)` -- renders the
    /// ``base.contact`` template for the partner recordset.
    async fn contact_value_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `value` is a recordset (value.sudo().with_context(show_address=True))
        // and the rendering goes through env['ir.qweb']._render('base.contact',
        // val, minimal_qcontext=True): both the record protocol and the qweb
        // engine (unit base-ir-qweb) are needed.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:867 `value` is a recordset argument and uses ir.qweb._render (unit base-ir-qweb)")
    }
}

method! {
    /// `IrQwebFieldQweb.record_to_html(record, field_name, options)` -- renders
    /// the ir.ui.view recordset stored in the field.
    async fn qweb_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `record[field_name]` is a recordset and the rendering goes through
        // env['ir.qweb']._render(view.id, options.get('values', {})): same
        // protocol and engine gaps as the contact converter.
        let _ = (recs, args, kwargs);
        todo!("TODO(port): ir_qweb_fields.py:919 `record` is a recordset argument and uses ir.qweb._render (unit base-ir-qweb)")
    }
}

/// The classes of this unit file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IrQwebField),
        Arc::new(IrQwebFieldInteger),
        Arc::new(IrQwebFieldFloat),
        Arc::new(IrQwebFieldDate),
        Arc::new(IrQwebFieldDatetime),
        Arc::new(IrQwebFieldText),
        Arc::new(IrQwebFieldSelection),
        Arc::new(IrQwebFieldMany2one),
        Arc::new(IrQwebFieldMany2many),
        Arc::new(IrQwebFieldOne2many),
        Arc::new(IrQwebFieldHtml),
        Arc::new(IrQwebFieldImage),
        Arc::new(IrQwebFieldImage_Url),
        Arc::new(IrQwebFieldMonetary),
        Arc::new(IrQwebFieldFloat_Time),
        Arc::new(IrQwebFieldTime),
        Arc::new(IrQwebFieldDuration),
        Arc::new(IrQwebFieldRelative),
        Arc::new(IrQwebFieldBarcode),
        Arc::new(IrQwebFieldContact),
        Arc::new(IrQwebFieldQweb),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// Minimal `block_on` for the test futures (the unit crate has no async
    /// runtime in its dependency list; these futures complete without external
    /// wakeups -- detached environment, no database).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::sync::Arc;
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWaker;
        impl Wake for NoopWaker {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoopWaker));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// The `en_US` lang data the Python test database installs by default.
    fn en_us() -> LangInfo {
        LangInfo::default_en_us()
    }

    /// A registry with the `ir.qweb.field` converter, the integer subclass and
    /// the barcode converter (methods chained like the registry composition
    /// would do).
    fn converter_env() -> Environment {
        let mut registry = Registry::init("qweb_fields_test", Vec::new());
        let mut field = ModelClass::new("ir.qweb.field", ModelMeta::new("ir.qweb.field").abstract_());
        field.methods.insert(
            "get_available_options".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new(
                "get_available_options",
                field_get_available_options,
            )])),
        );
        field.methods.insert(
            "value_to_html".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("value_to_html", field_value_to_html)])),
        );
        registry.models.insert("ir.qweb.field".into(), Arc::new(field));

        let mut integer = ModelClass::new("ir.qweb.field.integer", ModelMeta::new("ir.qweb.field.integer"));
        integer.methods.insert(
            "get_available_options".into(),
            Arc::new(MethodChain::from_methods(vec![
                Method::new("get_available_options", integer_get_available_options),
                Method::new("get_available_options", field_get_available_options),
            ])),
        );
        registry.models.insert("ir.qweb.field.integer".into(), Arc::new(integer));

        let mut barcode = ModelClass::new("ir.qweb.field.barcode", ModelMeta::new("ir.qweb.field.barcode"));
        barcode.methods.insert(
            "value_to_html".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("value_to_html", barcode_value_to_html)])),
        );
        registry.models.insert("ir.qweb.field.barcode".into(), Arc::new(barcode));

        Environment::detached(Arc::new(registry))
    }

    async fn call_value_to_html(env: &Environment, model: &str, value: Value, options: Object) -> Value {
        let recs = env.model(model);
        match recs
            .call("value_to_html", &[value], &vals!({"options": Value::Object(options)}))
            .await
            .unwrap()
        {
            Ret::Value(value) => value,
            other => panic!("expected a value, got {other:?}"),
        }
    }

    fn str_of(value: &Value) -> &str {
        value.as_str().expect("expected a string value")
    }

    // -- nl2br / nl2br_enclose ------------------------------------------

    #[test]
    fn test_nl2br_escapes_and_converts_newlines() {
        assert_eq!(nl2br(&v!("a\nb")), "a<br>\nb");
        assert_eq!(nl2br(&v!("<b>&x</b>")), "&lt;b&gt;&amp;x&lt;/b&gt;");
        assert_eq!(nl2br(&Value::Null), "");
    }

    #[test]
    fn test_nl2br_enclose_wraps_the_content() {
        assert_eq!(nl2br_enclose(&v!("a\nb"), "div"), "<div>a<br>\nb</div>");
        assert_eq!(nl2br_enclose(&v!("x"), "p"), "<p>x</p>");
    }

    // -- base value_to_html, through the registry ------------------------

    #[test]
    fn test_base_value_to_html_escapes() {
        block_on(async {
            let env = converter_env();
            let rendered = call_value_to_html(&env, "ir.qweb.field", v!("a<b & bold"), Object::new()).await;
            assert_eq!(str_of(&rendered), "a&lt;b &amp; bold");
            // None and False render as ''
            let rendered = call_value_to_html(&env, "ir.qweb.field", Value::Null, Object::new()).await;
            assert_eq!(str_of(&rendered), "");
            let rendered = call_value_to_html(&env, "ir.qweb.field", Value::Bool(false), Object::new()).await;
            assert_eq!(str_of(&rendered), "");
        });
    }

    #[test]
    fn test_get_available_options_merges_the_super_options() {
        block_on(async {
            let env = converter_env();
            let recs = env.model("ir.qweb.field.integer");
            let options = match recs.call("get_available_options", &[], &Object::new()).await.unwrap() {
                Ret::Value(Value::Object(options)) => options,
                other => panic!("expected a dict, got {other:?}"),
            };
            assert!(options.contains_key("format_decimalized_number"));
            assert!(options.contains_key("precision_digits"));
        });
    }

    // -- integer ---------------------------------------------------------

    #[test]
    fn test_integer_value_to_html() {
        // TestQwebFieldInteger.test_integer_value_to_html (the lang data is
        // the en_US one the test database installs by default)
        let lang = en_us();
        assert_eq!(integer_to_html(1000.0, &lang, &Object::new()).unwrap(), "1,000");
        assert_eq!(
            integer_to_html(1000000.0, &lang, &vals!({"format_decimalized_number": true})).unwrap(),
            "1M"
        );
        assert_eq!(
            integer_to_html(
                125125.0,
                &lang,
                &vals!({"format_decimalized_number": true, "precision_digits": 3})
            )
            .unwrap(),
            "125.125k"
        );
    }

    // -- float -----------------------------------------------------------

    #[test]
    fn test_float_value_to_html_no_precision() {
        let lang = en_us();
        // precision None => 6, min_precision None => 1
        assert_eq!(float_to_html(3.0, 6, Some(1), &lang).unwrap(), "3.0");
        assert_eq!(float_to_html(3.1, 6, Some(1), &lang).unwrap(), "3.1");
        assert_eq!(float_to_html(3.1231239, 6, Some(1), &lang).unwrap(), "3.123124");
    }

    #[test]
    fn test_float_value_to_html_with_precision() {
        let lang = en_us();
        assert_eq!(float_to_html(3.0, 3, None, &lang).unwrap(), "3.000");
        assert_eq!(float_to_html(3.1, 3, None, &lang).unwrap(), "3.100");
        assert_eq!(float_to_html(3.123, 3, None, &lang).unwrap(), "3.123");
        assert_eq!(float_to_html(3.1239, 3, None, &lang).unwrap(), "3.124");
    }

    #[test]
    fn test_float_value_to_html_with_min_precision() {
        let lang = en_us();
        assert_eq!(float_to_html(0.0, 6, Some(3), &lang).unwrap(), "0.000");
        assert_eq!(float_to_html(3.0, 6, Some(3), &lang).unwrap(), "3.000");
        assert_eq!(float_to_html(3.1, 6, Some(3), &lang).unwrap(), "3.100");
        assert_eq!(float_to_html(3.123, 6, Some(3), &lang).unwrap(), "3.123");
        assert_eq!(float_to_html(3.1239, 6, Some(3), &lang).unwrap(), "3.1239");
        assert_eq!(float_to_html(3.1231239, 6, Some(3), &lang).unwrap(), "3.123124");
        assert_eq!(float_to_html(528000000.0, 6, Some(3), &lang).unwrap(), "528,000,000.000");
        assert_eq!(
            float_to_html(1234567890.1234567890, 6, Some(3), &lang).unwrap(),
            "1,234,567,890.1235"
        );
        // min_precision: 0
        assert_eq!(float_to_html(0.0, 6, Some(0), &lang).unwrap(), "0");
        assert_eq!(float_to_html(3.0, 6, Some(0), &lang).unwrap(), "3");
        assert_eq!(float_to_html(3.1, 6, Some(0), &lang).unwrap(), "3.1");
        assert_eq!(float_to_html(3.123, 6, Some(0), &lang).unwrap(), "3.123");
    }

    #[test]
    fn test_float_value_to_html_with_precision_and_min_precision() {
        let lang = en_us();
        assert_eq!(float_to_html(3.0, 4, Some(3), &lang).unwrap(), "3.000");
        assert_eq!(float_to_html(3.1, 4, Some(3), &lang).unwrap(), "3.100");
        assert_eq!(float_to_html(3.123, 4, Some(3), &lang).unwrap(), "3.123");
        assert_eq!(float_to_html(3.1239, 4, Some(3), &lang).unwrap(), "3.1239");
        assert_eq!(float_to_html(3.12349, 4, Some(3), &lang).unwrap(), "3.1235");
        // min_precision: 0, precision: 4
        assert_eq!(float_to_html(3.0, 4, Some(0), &lang).unwrap(), "3");
        assert_eq!(float_to_html(3.1, 4, Some(0), &lang).unwrap(), "3.1");
        assert_eq!(float_to_html(3.123, 4, Some(0), &lang).unwrap(), "3.123");
        assert_eq!(float_to_html(3.1239, 4, Some(0), &lang).unwrap(), "3.1239");
        assert_eq!(float_to_html(3.12349, 4, Some(0), &lang).unwrap(), "3.1235");
    }

    // -- date ------------------------------------------------------------

    #[test]
    fn test_date_value_to_html() {
        let lang = en_us();
        // the lang default format '%m/%d/%Y'
        let rendered = date_to_html(&Value::Date(NaiveDate::from_ymd_opt(2021, 11, 12).unwrap()), &lang, None).unwrap();
        assert_eq!(rendered, "11/12/2021");
        // an explicit LDML format
        let rendered = date_to_html(
            &Value::Date(NaiveDate::from_ymd_opt(2021, 11, 12).unwrap()),
            &lang,
            Some("yyyy-MM-dd"),
        )
        .unwrap();
        assert_eq!(rendered, "2021-11-12");
        // falsy values render empty
        let rendered = date_to_html(&Value::Bool(false), &lang, None).unwrap();
        assert_eq!(rendered, "");
    }

    // -- datetime --------------------------------------------------------

    #[test]
    fn test_datetime_value_to_html() {
        let lang = en_us();
        let value = NaiveDateTime::parse_from_str("2021-11-12 09:30:00", "%Y-%m-%d %H:%M:%S").unwrap();
        // an explicit LDML pattern
        let rendered = datetime_to_html(value, &lang, &vals!({"format": "yyyy-MM-dd HH:mm:ss"})).unwrap();
        assert_eq!(rendered, "2021-11-12 09:30:00");
        // no format: the lang's posix formats through posix_to_ldml
        // (en_US: '%m/%d/%Y %H:%M:%S' => 'MM/dd/yyyy HH:mm:ss'; babel would
        // use the CLDR short patterns, the port falls back on the en_US ones)
        let rendered = datetime_to_html(value, &lang, &Object::new()).unwrap();
        assert_eq!(rendered, "11/12/2021 09:30:00");
        // hide_seconds
        let rendered = datetime_to_html(value, &lang, &vals!({"hide_seconds": true})).unwrap();
        assert_eq!(rendered, "11/12/2021 09:30");
        // date_only / time_only
        let rendered = datetime_to_html(value, &lang, &vals!({"date_only": true})).unwrap();
        assert_eq!(rendered, "11/12/2021");
        let rendered = datetime_to_html(value, &lang, &vals!({"time_only": true})).unwrap();
        assert_eq!(rendered, "09:30:00");
    }

    // -- text ------------------------------------------------------------

    #[test]
    fn test_text_value_to_html_escapes_and_converts_newlines() {
        assert_eq!(text_to_html(&v!("a\nb")), "a<br>\nb");
        assert_eq!(text_to_html(&v!("<x>")), "&lt;x&gt;");
        assert_eq!(text_to_html(&Value::Bool(false)), "");
    }

    // -- selection -------------------------------------------------------

    #[test]
    fn test_selection_value_to_html() {
        let selection = vals!({"draft": "Draft", "empty": false});
        assert_eq!(selection_to_html(&v!("draft"), &selection).unwrap(), "Draft");
        // an unknown value is kept
        assert_eq!(selection_to_html(&v!("other"), &selection).unwrap(), "other");
        // a falsy label renders ''
        assert_eq!(selection_to_html(&v!("empty"), &selection).unwrap(), "");
        // a falsy value renders ''
        assert_eq!(selection_to_html(&Value::Bool(false), &selection).unwrap(), "");
    }

    // -- monetary --------------------------------------------------------

    #[test]
    fn test_monetary_value_to_html() {
        let lang = en_us();
        let usd = CurrencyInfo {
            symbol: Some("$".to_string()),
            position: "before".to_string(),
            decimal_places: 2,
        };
        let rendered = monetary_to_html(123.45, &usd, &lang, 2, false).unwrap();
        assert!(rendered.contains("123.45"), "{rendered}");
        assert!(rendered.contains("$"), "{rendered}");
        assert_eq!(rendered, "$\u{00A0}<span class=\"oe_currency_value\">123.45</span>");
        // label_price splits the integer and decimal parts
        let rendered = monetary_to_html(123.45, &usd, &lang, 2, true).unwrap();
        assert!(rendered.contains("style=\"font-size:0.5em\""), "{rendered}");
        // a zero amount is rendered as 0.00 (float_is_zero)
        let rendered = monetary_to_html(0.0001, &usd, &lang, 2, false).unwrap();
        assert!(rendered.contains("0.00"), "{rendered}");
        // position 'after'
        let eur = CurrencyInfo {
            symbol: Some("€".to_string()),
            position: "after".to_string(),
            decimal_places: 2,
        };
        let rendered = monetary_to_html(42.0, &eur, &lang, 2, false).unwrap();
        assert_eq!(rendered, "<span class=\"oe_currency_value\">42.00</span>\u{00A0}€");
    }

    // -- float_time ------------------------------------------------------

    #[test]
    fn test_float_time_value_to_html() {
        // format_duration (tools): 1.5 as "01:30"
        assert_eq!(format_duration(1.5), "01:30");
        assert_eq!(format_duration(0.0), "00:00");
        assert_eq!(format_duration(-1.5), "-01:30");
    }

    // -- time ------------------------------------------------------------

    #[test]
    fn test_time_value_to_html() {
        let lang = en_us();
        // TestQwebFieldTime.test_time_value_to_html (the explicit patterns are
        // LDML and match the Python results)
        assert_eq!(time_to_html(0.0, &lang, "h:mm a").unwrap(), "12:00 AM");
        assert_eq!(time_to_html(11.75, &lang, "h:mm a").unwrap(), "11:45 AM");
        assert_eq!(time_to_html(12.0, &lang, "h:mm a").unwrap(), "12:00 PM");
        assert_eq!(time_to_html(14.25, &lang, "h:mm a").unwrap(), "2:15 PM");
        assert_eq!(time_to_html(15.1, &lang, "HH:mm:SS").unwrap(), "15:06:00");
        // Only positive values can be used
        assert!(time_to_html(-6.5, &lang, "short").is_err());
        // Only values inferior to 24 can be used
        assert!(time_to_html(24.0, &lang, "short").is_err());
    }

    // -- duration --------------------------------------------------------

    #[test]
    fn test_duration_value_to_html_digital() {
        let digital = vals!({"digital": true});
        // 1.5 hours, rounded to the second: "01:30:00"
        assert_eq!(
            duration_to_html(1.5, &vals!({"digital": true, "unit": "hour"})).unwrap(),
            "01:30:00"
        );
        // 90 seconds: "01:30" (the hour section is empty and skipped)
        assert_eq!(duration_to_html(90.0, &digital).unwrap(), "01:30");
        // negative values carry the sign
        assert_eq!(duration_to_html(-90.0, &digital).unwrap(), "-01:30");
        // a zero value with unit=second: only the second section survives
        // (the hour/minute sections are skipped because their unit is above
        // the factor)
        assert_eq!(duration_to_html(0.0, &digital).unwrap(), "00");
        // digital + a rounding unit above the hour clamps to the hour:
        // 1.5 hours rounded to the hour => "02" (round half to even; the
        // empty minute/second sections are skipped, their unit being under
        // the rounding unit)
        assert_eq!(
            duration_to_html(1.5, &vals!({"digital": true, "unit": "hour", "round": "day"})).unwrap(),
            "02"
        );
    }

    // -- barcode ---------------------------------------------------------

    #[test]
    fn test_barcode_empty_and_non_ascii_values() {
        block_on(async {
            // These two paths do not reach ir.actions.report.barcode, so they
            // run against the fixture registry: empty => '', non-ASCII =>
            // nl2br(value).
            let env = converter_env();
            let rendered = call_value_to_html(&env, "ir.qweb.field.barcode", v!(""), Object::new()).await;
            assert_eq!(str_of(&rendered), "");
            let rendered = call_value_to_html(&env, "ir.qweb.field.barcode", v!("héllo"), Object::new()).await;
            assert_eq!(str_of(&rendered), "héllo");
        });
    }
}
