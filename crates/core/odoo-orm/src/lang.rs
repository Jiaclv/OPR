//! The lang-dependent helpers of `odoo/tools/misc.py` over the ORM:
//! `get_lang` (misc.py:1277) and its users `formatLang` (:1311),
//! `format_date` (:1384), `parse_date` (:1427), `format_datetime` (:1447) and
//! `format_time` (:1498).
//!
//! odoo-tools holds their pure-data forms over a `LangInfo` (the formatting
//! itself, without the ORM); here the lang is resolved from the registry's
//! `res.lang` (`get_installed`, `_get_data`), the timezone from `res.users.tz`,
//! the precision from `decimal.precision.precision_get` and the currency from
//! a `res.currency` record, like in Python.
//!
//! The babel deviations of odoo-tools apply (English month names, no CLDR
//! patterns for unknown locales); `format_date` does not convert a datetime
//! string to the user's timezone (`Datetime.context_timestamp`), as its
//! odoo-tools form.

use odoo::prelude::*;
use odoo_tools::misc::lang::{self, CurrencyInfo, LangInfo, RoundingMethod};

use crate::method::Ret;
use crate::records::Records;

/// `get_lang(env, lang_code=None)` (misc.py:1277): retrieve the first lang
/// installed, by checking the parameter `lang_code`, the context and then the
/// company. If no lang is installed from those variables, fallback on english
/// or on the first lang installed in the system.
pub async fn get_lang(recs: &Records, lang_code: Option<&str>) -> OdooResult<LangInfo> {
    let lang_model = recs.model("res.lang");
    // Python: langs = [code for code, _ in env['res.lang'].get_installed()]
    let installed = lang_model.call("get_installed", &[], &Object::new()).await?;
    let Ret::Value(pairs) = installed else {
        return Err(OdooError::internal("res.lang.get_installed did not return a list of (code, name) pairs"));
    };
    let langs: Vec<String> = pairs
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(|pair| match pair {
            Value::Array(items) | Value::Tuple(items) => items.first(),
            _ => None,
        })
        .map(Value::to_string)
        .collect();
    let installed = |code: &str| langs.iter().any(|lang| lang == code);
    // Python: lang = 'en_US' if 'en_US' in langs else langs[0]
    let mut lang = if installed("en_US") {
        "en_US".to_string()
    } else {
        langs
            .first()
            .cloned()
            .ok_or_else(|| OdooError::internal("get_lang(): no language is installed"))?
    };
    // Python: if lang_code and lang_code in langs: lang = lang_code
    //        elif (context_lang := env.context.get('lang')) in langs: ...
    //        elif (company_lang := env.user.with_context(lang='en_US')
    //              .company_id.partner_id.lang) in langs: ...
    let context_lang = recs.env().context().get("lang").filter(|value| value.is_truthy()).map(Value::to_string);
    let mut resolved = false;
    if let Some(code) = lang_code.filter(|code| installed(code)) {
        lang = code.to_string();
        resolved = true;
    }
    if !resolved {
        if let Some(code) = context_lang.as_deref().filter(|code| installed(code)) {
            lang = code.to_string();
            resolved = true;
        }
    }
    if !resolved {
        let mut context = Object::new();
        context.insert("lang".to_string(), v!("en_US"));
        let company_lang = recs
            .env()
            .user()
            .with_context(context)
            .recs("company_id")
            .await?
            .recs("partner_id")
            .await?
            .get("lang")
            .await?;
        if let Some(code) = company_lang.as_str().filter(|code| installed(code)) {
            lang = code.to_string();
        }
    }
    // Python: env['res.lang']._get_data(code=lang)
    let mut kwargs = Object::new();
    kwargs.insert("code".to_string(), Value::from(lang.as_str()));
    let data = lang_model.call("_get_data", &[], &kwargs).await?;
    let Ret::Value(data) = data else {
        return Err(OdooError::internal("res.lang._get_data did not return the language data"));
    };
    lang_info_of(&data)
}

/// The `LangData` of `res.lang._get_data(..)` (a value object) as the data of
/// odoo-tools.
pub fn lang_info_of(data: &Value) -> OdooResult<LangInfo> {
    let text = |key: &str| data.get(key).map(Value::to_string).unwrap_or_default();
    Ok(LangInfo {
        id: data.get("id").and_then(Value::as_i64).unwrap_or_default(),
        code: text("code"),
        date_format: text("date_format"),
        time_format: text("time_format"),
        decimal_point: text("decimal_point"),
        thousands_sep: text("thousands_sep"),
        // the Python literal of the grouping list, e.g. "[3, 0]"
        grouping: data.get("grouping").map(|grouping| grouping.py_repr()).unwrap_or_else(|| "[3, 0]".to_string()),
    })
}

/// `format_date(env, value, lang_code=None, date_format=False)` (misc.py:1384):
/// the date in the given LDML format, or in the default format of the lang.
pub async fn format_date(recs: &Records, value: &Value, lang_code: Option<&str>, date_format: Option<&str>) -> OdooResult<String> {
    let lang = get_lang(recs, lang_code).await?;
    lang::format_date(value, &lang, date_format)
}

/// `parse_date(env, value, lang_code=None)` (misc.py:1427): the date of the
/// localized string, or the string itself when it does not parse.
pub async fn parse_date(recs: &Records, value: &str, lang_code: Option<&str>) -> OdooResult<Value> {
    let lang = get_lang(recs, lang_code).await?;
    Ok(lang::parse_date(value, &lang))
}

/// `tz or env.user.tz or 'UTC'` (misc.py:1472, 1527).
async fn timezone_of(recs: &Records, tz: Option<&str>) -> OdooResult<Option<String>> {
    if let Some(tz) = tz.filter(|tz| !tz.is_empty()) {
        return Ok(Some(tz.to_string()));
    }
    let user_tz = recs.env().user().get("tz").await?;
    Ok(user_tz.as_str().filter(|tz| !tz.is_empty()).map(str::to_string))
}

/// `format_datetime(env, value, tz=False, dt_format='medium', lang_code=None)`
/// (misc.py:1447).
pub async fn format_datetime(
    recs: &Records,
    value: &Value,
    tz: Option<&str>,
    dt_format: &str,
    lang_code: Option<&str>,
) -> OdooResult<String> {
    let lang = get_lang(recs, lang_code).await?;
    let tz = timezone_of(recs, tz).await?;
    lang::format_datetime(value, tz.as_deref(), dt_format, &lang)
}

/// `format_time(env, value, tz=False, time_format='medium', lang_code=None)`
/// (misc.py:1498).
pub async fn format_time(
    recs: &Records,
    value: &Value,
    tz: Option<&str>,
    time_format: &str,
    lang_code: Option<&str>,
) -> OdooResult<String> {
    let lang = get_lang(recs, lang_code).await?;
    let tz = timezone_of(recs, tz).await?;
    lang::format_time(value, tz.as_deref(), time_format, &lang)
}

/// `formatLang(env, value, digits=2, grouping=True, dp=None, currency_obj=None,
/// rounding_method='HALF-EVEN', rounding_unit='decimals')` (misc.py:1311): the
/// number formatted in the language format — `dp` is the name of a
/// `decimal.precision` record, `currency_obj` a `res.currency` record.
pub async fn format_lang(
    recs: &Records,
    value: &Value,
    digits: i32,
    grouping: bool,
    dp: Option<&str>,
    currency_obj: Option<&Records>,
    rounding_method: RoundingMethod,
    rounding_unit: &str,
) -> OdooResult<String> {
    // Python: if value == '': return ''
    if matches!(value, Value::Str(text) if text.is_empty()) {
        return Ok(String::new());
    }
    let value = value.as_f64().unwrap_or(0.0);
    // Python: if rounding_unit == 'decimals': if dp: digits =
    // env['decimal.precision'].precision_get(dp); elif currency_obj: ...
    let precision = match dp {
        Some(dp) if rounding_unit == "decimals" => {
            let precision = recs.model("decimal.precision").call("precision_get", &[v!(dp)], &Object::new()).await?;
            let Ret::Value(precision) = precision else {
                return Err(OdooError::internal("decimal.precision.precision_get did not return a number"));
            };
            Some(precision.as_i64().unwrap_or(2))
        }
        _ => None,
    };
    let currency = match currency_obj {
        Some(currency) => Some(CurrencyInfo {
            symbol: currency.get("symbol").await?.as_str().filter(|symbol| !symbol.is_empty()).map(str::to_string),
            position: currency.get("position").await?.to_string(),
            decimal_places: currency.get("decimal_places").await?.as_i64().unwrap_or(2) as i32,
        }),
        None => None,
    };
    let lang = get_lang(recs, None).await?;
    lang::format_lang(&lang, value, digits, grouping, precision, currency.as_ref(), rounding_method, rounding_unit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::method::{Method, Params};
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    // The two installed languages of the fixture, English and French.
    crate::method! {
        async fn get_installed(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            Ok(Ret::Value(Value::from_vec([
                Value::from_vec([v!("fr_FR"), v!("Français")]),
                Value::from_vec([v!("en_US"), v!("English")]),
            ])))
        }
    }

    // The language data of the fixture (`res.lang._get_data(code=..)`).
    crate::method! {
        async fn get_data(_recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(_args, kwargs);
            let code: String = p.get("code", String::new())?;
            p.done()?;
            let data = match code.as_str() {
                "fr_FR" => v!({"id": 2, "code": "fr_FR", "date_format": "%d/%m/%Y", "time_format": "%H:%M:%S",
                                "decimal_point": ",", "thousands_sep": "\u{00a0}", "grouping": v!([3, 0])}),
                _ => v!({"id": 1, "code": "en_US", "date_format": "%m/%d/%Y", "time_format": "%H:%M:%S",
                                "decimal_point": ".", "thousands_sep": ",", "grouping": v!([3, 0])}),
            };
            Ok(Ret::Value(data))
        }
    }

    // `decimal.precision.precision_get('price')`
    crate::method! {
        async fn precision_get(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            let mut p = Params::new(args, _kwargs);
            let name: String = p.get("name", String::new())?;
            p.done()?;
            Ok(Ret::Value(v!(if name == "price" { 4 } else { 2 })))
        }
    }

    fn method(name: &'static str, func: crate::method::MethodFn) -> Arc<MethodChain> {
        Arc::new(MethodChain::from_methods(vec![Method::new(name, func)]))
    }

    /// An environment with `res.lang`, `res.users` and `decimal.precision`;
    /// the fixture user has no company (its `company_id` is cached as unset).
    async fn env(context_lang: Option<&str>) -> Environment {
        let mut registry = Registry::init("lang_test_db", Vec::new());
        let mut lang = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        lang.fields.insert("id".into(), FieldDef::id());
        lang.methods.insert("get_installed".into(), method("get_installed", get_installed));
        lang.methods.insert("_get_data".into(), method("_get_data", get_data));
        registry.set_model("res.lang", Arc::new(lang));
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), FieldDef::id());
        let mut tz = FieldDef::char("tz");
        tz.setup_attrs("res.users", "tz");
        users.fields.insert("tz".into(), tz);
        let mut company_id = FieldDef::many2one("company_id", "res.company");
        company_id.setup_attrs("res.users", "company_id");
        users.fields.insert("company_id".into(), company_id);
        registry.set_model("res.users", Arc::new(users));
        // the company chain the user's lang is read through (company_id.partner_id.lang)
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        company.fields.insert("id".into(), FieldDef::id());
        let mut partner_id = FieldDef::many2one("partner_id", "res.partner");
        partner_id.setup_attrs("res.company", "partner_id");
        company.fields.insert("partner_id".into(), partner_id);
        registry.set_model("res.company", Arc::new(company));
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        let mut lang = FieldDef::char("lang");
        lang.setup_attrs("res.partner", "lang");
        partner.fields.insert("lang".into(), lang);
        registry.set_model("res.partner", Arc::new(partner));
        let mut precision = ModelClass::new("decimal.precision", ModelMeta::new("decimal.precision"));
        precision.fields.insert("id".into(), FieldDef::id());
        precision.methods.insert("precision_get".into(), method("precision_get", precision_get));
        registry.set_model("decimal.precision", Arc::new(precision));
        let mut env = Environment::detached_as(Arc::new(registry), 1, true);
        if let Some(code) = context_lang {
            env = env.derived(None, Some(vals! {"lang": code}), None).expect("derived environment");
        }
        // the user has no company and no timezone (both read by get_lang /
        // format_datetime)
        let user = env.user();
        for name in ["company_id", "tz"] {
            let field = user.class().get_field(name).unwrap().clone();
            env.cache().set(&user, &field, Value::Bool(false), false).await.unwrap();
        }
        env
    }

    fn recs(env: &Environment) -> Records {
        env.model("res.lang")
    }

    /// The resolution order of `get_lang`: the parameter, the context, the
    /// company, then english or the first installed language.
    #[tokio::test]
    async fn test_get_lang_resolution_order() {
        // no lang code, no context: english (installed)
        let lang = get_lang(&recs(&env(None).await), None).await.unwrap();
        assert_eq!(lang, LangInfo::default_en_us());
        // the parameter wins
        let lang = get_lang(&recs(&env(None).await), Some("fr_FR")).await.unwrap();
        assert_eq!(lang.id, 2);
        assert_eq!(lang.code, "fr_FR");
        assert_eq!(lang.date_format, "%d/%m/%Y");
        assert_eq!(lang.decimal_point, ",");
        assert_eq!(lang.grouping, "[3, 0]");
        // an unknown parameter falls back on the context
        let lang = get_lang(&recs(&env(Some("fr_FR")).await), Some("de_DE")).await.unwrap();
        assert_eq!(lang.code, "fr_FR");
        // an unknown context lang falls back on the company lang (none for
        // the fixture user), then on english
        let lang = get_lang(&recs(&env(Some("de_DE")).await), None).await.unwrap();
        assert_eq!(lang.code, "en_US");
    }

    /// `format_date`, `format_datetime` and `format_lang` over the registry.
    #[tokio::test]
    async fn test_formatting_helpers_use_the_registry() {
        let any = recs(&env(None).await);
        // formatLang with a decimal precision of the registry
        assert_eq!(
            format_lang(&any, &v!(1234.5), 2, true, Some("price"), None, RoundingMethod::HalfEven, "decimals").await.unwrap(),
            "1,234.5000"
        );
        assert_eq!(format_lang(&any, &v!(1234.5), 2, false, None, None, RoundingMethod::HalfEven, "decimals").await.unwrap(), "1234.50");
        assert_eq!(format_lang(&any, &v!(""), 2, true, None, None, RoundingMethod::HalfEven, "decimals").await.unwrap(), "");
        assert_eq!(
            format_lang(&any, &v!(1234567.0), 2, true, None, None, RoundingMethod::HalfEven, "thousands").await.unwrap(),
            "1,235k"
        );
        // format_date in the lang of the context
        let recs_fr = recs(&env(Some("fr_FR")).await);
        assert_eq!(format_date(&recs_fr, &Value::from("2026-12-22"), None, None).await.unwrap(), "22/12/2026");
        assert_eq!(format_date(&any, &Value::from("2026-12-22"), None, None).await.unwrap(), "12/22/2026");
        assert_eq!(
            format_datetime(&recs_fr, &Value::from("2026-12-22 18:30:00"), None, "medium", None).await.unwrap(),
            "22/12/2026 18:30:00"
        );
        assert_eq!(
            parse_date(&recs_fr, "22/12/2026", None).await.unwrap(),
            Value::Date(odoo::value::parse_date("2026-12-22").unwrap())
        );
    }
}
