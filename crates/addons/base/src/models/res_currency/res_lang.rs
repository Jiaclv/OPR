//! Port of `odoo/addons/base/models/res_lang.py` (unit base-res-currency).
//!
//! Submodule of the unit file `res_currency.rs`; `defs()` there lists
//! `ResLang` after the two currency classes.

use std::sync::OnceLock;

use chrono::Datelike;
use odoo_orm::fields::SelectionSpec;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::models_cached;
use odoo_orm::prelude::*;
use odoo_tools::misc::{lang_format, LangInfo, DATETIME_FORMATS_MAP};
use regex::Regex;

/// `_logger = logging.getLogger(__name__)`.
fn logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.base.models.res_lang")
}

// ---------------------------------------------------------------------------
// LangData (res_lang.py:17-54).
// ---------------------------------------------------------------------------

/// `LangData(Mapping)`: a ``dict``-like class which can access field values
/// like a ``res.lang`` record.
///
/// Python reads the fields as attributes (`lang_data.url_code`); the port
/// reads them with [`LangData::get`] (there is no `__getattr__`). `__hash__`
/// is dropped: `LangData` is never used as a dict key in the port.
#[derive(Clone, Debug)]
pub struct LangData {
    data: Object,
}

impl LangData {
    /// `LangData(data)`.
    pub fn new(data: Object) -> LangData {
        LangData { data }
    }

    /// A `LangData` with the keys of ``some`` set to `False`
    /// (Python: `LangData(dict.fromkeys(some_lang, False))`).
    pub fn dummy_like(some: &LangData) -> LangData {
        let mut data = Object::new();
        for key in some.data.keys() {
            data.insert(key.clone(), v!(false));
        }
        LangData { data }
    }

    /// The built-in `en_US` data, the last fallback of `tools.get_lang` (see
    /// [`lang_data_for_env`]).
    pub fn default_en_us() -> LangData {
        let value = v!({
            "id": 1,
            "name": "English (US)",
            "code": "en_US",
            "iso_code": "en_US",
            "url_code": "en_US",
            "active": true,
            "direction": "ltr",
            "date_format": "%m/%d/%Y",
            "time_format": "%H:%M:%S",
            "week_start": "7",
            "grouping": "[3,0]",
            "decimal_point": ".",
            "thousands_sep": ",",
            "flag_image_url": false,
        });
        LangData { data: value.as_object().cloned().unwrap_or_default() }
    }

    /// `__getitem__`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.data.get(key)
    }

    /// `__len__`.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// `__len__ == 0`.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// `__iter__` (the keys, like a `dict`).
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.data.keys().map(String::as_str)
    }

    /// The values, `dict.values()`.
    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.data.values()
    }

    /// `__contains__`.
    pub fn contains(&self, key: &str) -> bool {
        self.data.contains_key(key)
    }

    /// `__bool__`: `bool(self.id)`.
    pub fn is_truthy(&self) -> bool {
        self.data.get("id").is_some_and(Value::is_truthy)
    }

    /// The underlying mapping (`dict(lang_data)`).
    pub fn object(&self) -> &Object {
        &self.data
    }

    /// The data as a `Value`.
    pub fn into_value(self) -> Value {
        Value::Object(self.data)
    }
}

impl PartialEq for LangData {
    /// `__eq__`: `self.id == other.id` when both are `LangData`.
    fn eq(&self, other: &LangData) -> bool {
        match (self.data.get("id"), other.data.get("id")) {
            (Some(a), Some(b)) => a.py_eq(b),
            (None, None) => true,
            _ => false,
        }
    }
}

// ---------------------------------------------------------------------------
// LangDataDict (res_lang.py:57-80).
// ---------------------------------------------------------------------------

/// The canonical key of a field value (Python hashes the value itself; `Value`
/// has no `Hash`, so the canonical JSON is used, like `Records::grouped`).
pub fn key_of(value: &Value) -> String {
    value.to_json().to_string()
}

/// `LangDataDict(Mapping)`: a ``dict`` of [`LangData`] objects indexed by some
/// key, which returns a special dummy [`LangData`] for missing keys.
///
/// Python keys the dict by the (hashable) field values; the port keys it by
/// the canonical JSON of the value ([`key_of`]), which keeps `42` and `"42"`
/// apart.
#[derive(Clone, Debug, Default)]
pub struct LangDataDict {
    data: Vec<(String, LangData)>,
}

impl LangDataDict {
    /// `LangDataDict(data)`.
    pub fn new(data: Vec<(String, LangData)>) -> LangDataDict {
        LangDataDict { data }
    }

    /// Insert a `LangData` under the key value.
    pub fn insert(&mut self, key_value: &Value, data: LangData) {
        self.data.push((key_of(key_value), data));
    }

    /// `__getitem__`: the `LangData` of the key, or the dummy built from the
    /// first language when the key is missing (there should be at least one
    /// active language).
    pub fn get(&self, key: &Value) -> LangData {
        let key = key_of(key);
        self.data
            .iter()
            .find(|(existing, _)| *existing == key)
            .map(|(_, data)| data.clone())
            .unwrap_or_else(|| match self.data.first() {
                Some((_, some_lang)) => LangData::dummy_like(some_lang),
                None => LangData::new(Object::new()),
            })
    }

    /// `__len__`.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    /// `__len__ == 0`.
    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// `__iter__` over `(key, LangData)`.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &LangData)> {
        self.data.iter().map(|(key, data)| (key.as_str(), data))
    }

    /// `values()`.
    pub fn values(&self) -> impl Iterator<Item = &LangData> {
        self.data.iter().map(|(_, data)| data)
    }

    /// `__contains__`.
    pub fn contains(&self, key: &Value) -> bool {
        let key = key_of(key);
        self.data.iter().any(|(existing, _)| *existing == key)
    }
}

// ---------------------------------------------------------------------------
// Lang data of the environment (`tools.get_lang(self.env)` call sites).
// ---------------------------------------------------------------------------

/// The `LangInfo` of a `res.lang` record, for the `odoo_tools::misc`
/// formatting functions.
pub async fn lang_info_of_record(lang: &Records) -> OdooResult<LangInfo> {
    Ok(LangInfo {
        id: lang.id()?.as_i64().unwrap_or(0),
        code: lang.get("code").await?.to_string(),
        date_format: lang.get("date_format").await?.to_string(),
        time_format: lang.get("time_format").await?.to_string(),
        decimal_point: lang.get("decimal_point").await?.to_string(),
        thousands_sep: lang.get("thousands_sep").await?.to_string(),
        grouping: lang.get("grouping").await?.to_string(),
    })
}

/// The `LangInfo` of a [`LangData`].
pub fn lang_data_to_info(data: &LangData) -> OdooResult<LangInfo> {
    let field = |key: &str| -> String { data.get(key).map(Value::to_string).unwrap_or_default() };
    Ok(LangInfo {
        id: data.get("id").and_then(Value::as_i64).unwrap_or(0),
        code: field("code"),
        date_format: field("date_format"),
        time_format: field("time_format"),
        decimal_point: field("decimal_point"),
        thousands_sep: field("thousands_sep"),
        grouping: field("grouping"),
    })
}

/// `tools.get_lang(self.env)`: the language data of the environment.
///
/// Deviation (see the status file): the Python fallback chain (lang_code
/// parameter, context lang, user lang, company partner lang, then english or
/// the first installed language) is reduced to the context lang, then the
/// `en_US` record, then the built-in `en_US` data.
pub async fn lang_data_for_env(recs: &Records) -> OdooResult<LangData> {
    if let Some(code) = recs.env().lang().await? {
        let data = lang_data_of_code(recs, &code).await?;
        if data.is_truthy() {
            return Ok(data);
        }
    }
    let data = lang_data_of_code(recs, "en_US").await?;
    if data.is_truthy() {
        return Ok(data);
    }
    Ok(LangData::default_en_us())
}

/// The [`LangInfo`] of [`lang_data_for_env`].
pub async fn lang_info_for_env(recs: &Records) -> OdooResult<LangInfo> {
    let data = lang_data_for_env(recs).await?;
    if data.is_truthy() {
        lang_data_to_info(&data)
    } else {
        // the dummy has no usable formatting data; use the built-in en_US
        let built_in = LangData::default_en_us();
        lang_data_to_info(&built_in)
    }
}

/// The language data of a code (`res.lang._get_data(code=...)`).
async fn lang_data_of_code(recs: &Records, code: &str) -> OdooResult<LangData> {
    let kwargs = vals! {"code": code};
    get_data(&recs.model("res.lang"), &kwargs).await
}

// ---------------------------------------------------------------------------
// ResLang (res_lang.py:83-494).
// ---------------------------------------------------------------------------

/// `_disallowed_datetime_patterns = list(tools.misc.DATETIME_FORMATS_MAP)`
/// with `'%y'` removed (res_lang.py:94-95): this one is in fact allowed, just
/// not good practice.
pub fn disallowed_datetime_patterns() -> &'static [&'static str] {
    static PATTERNS: OnceLock<Vec<&'static str>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        DATETIME_FORMATS_MAP
            .iter()
            .map(|(pattern, _)| *pattern)
            .filter(|pattern| *pattern != "%y")
            .collect()
    })
}

/// Whether a `date_format` / `time_format` contains a disallowed directive
/// (`_check_format`, res_lang.py:169-176; empty formats are skipped, they are
/// falsy in the Python condition).
pub fn has_disallowed_pattern(time_format: &str, date_format: &str) -> bool {
    disallowed_datetime_patterns().iter().any(|pattern| {
        (!time_format.is_empty() && time_format.contains(pattern))
            || (!date_format.is_empty() && date_format.contains(pattern))
    })
}

/// `_get_date_format_selection(self)` (res_lang.py:97): the date format
/// selection with the examples of the given year.
pub fn date_format_selection(current_year: i32) -> Vec<(String, String)> {
    vec![
        ("%d/%m/%Y".to_string(), format!("31/01/{current_year}")),
        ("%m/%d/%Y".to_string(), format!("01/31/{current_year}")),
        ("%Y/%m/%d".to_string(), format!("{current_year}/01/31")),
        ("%d-%m-%Y".to_string(), format!("31-01-{current_year}")),
        ("%m-%d-%Y".to_string(), format!("01-31-{current_year}")),
        ("%Y-%m-%d".to_string(), format!("{current_year}-01-31")),
        ("%d.%m.%Y".to_string(), format!("31.01.{current_year}")),
        ("%m.%d.%Y".to_string(), format!("01.31.{current_year}")),
        ("%Y.%m.%d".to_string(), format!("{current_year}.01.31")),
    ]
}

/// `fix_xa0(s)` (res_lang.py:243): fix badly-encoded non-breaking space
/// Unicode character from locale.localeconv(), coercing to utf-8, as some
/// platform seem to output localeconv() in their system encoding, e.g.
/// Windows-1252.
pub fn fix_xa0(s: &str) -> String {
    if s == "\u{00a0}" {
        // Python: '\xc2\xa0' -- the two characters U+00C2 U+00A0
        return "\u{00c2}\u{00a0}".to_string();
    }
    s.to_string()
}

/// `fix_datetime_format(format)` (res_lang.py:251): Python's strftime supports
/// only the format directives that are available on the platform's libc, so in
/// order to be 100% cross-platform we map to the directives required by the C
/// standard (1989 version), always available on platforms with a C standard
/// implementation.
pub fn fix_datetime_format(format: &str) -> String {
    // For some locales, nl_langinfo returns a D_FMT/T_FMT that contains
    // unsupported '%-' patterns, e.g. for cs_CZ
    let mut result = format.replace("%-", "%");
    for (pattern, replacement) in DATETIME_FORMATS_MAP {
        result = result.replace(pattern, replacement);
    }
    result
}

/// `fix_grouping(grouping)` (res_lang.py:264): keep the grouping when it is
/// one of the values of the `grouping` field selection (the selection is
/// defined in this same file), else the international grouping.
pub fn fix_grouping(grouping: &str) -> String {
    let grouping = grouping.replace(' ', "");
    if grouping == "[3,0]" || grouping == "[3,2,0]" {
        return grouping;
    }
    "[3,0]".to_string()
}

/// `ResLang(models.CachedModel)`: `_name = 'res.lang'`.
pub struct ResLang;

impl ModelDef for ResLang {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.lang")
            .description("Language")
            .order("active desc,name")
            .sql_constraint(SqlConstraint::new(
                "name_uniq",
                "unique(name)",
                "The name of the language must be unique!",
            ))
            .sql_constraint(SqlConstraint::new(
                "code_uniq",
                "unique(code)",
                "The code of the language must be unique!",
            ))
            .sql_constraint(SqlConstraint::new(
                "url_code_uniq",
                "unique(url_code)",
                "The URL code of the language must be unique!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Python: `copy=mark_as_copy('name')` -- the callable copy marker
            // is not portable through `FieldDef.copy(bool)`, see the status
            // file.
            FieldDef::char("name").required(true).copy(true),
            FieldDef::char("code")
                .string("Locale Code")
                .required(true)
                .copy(true)
                .help("This field is used to set/get locales for user"),
            FieldDef::char("iso_code")
                .string("ISO code")
                .help("This ISO code is the name of po files to use for translations"),
            FieldDef::char("url_code")
                .string("URL Code")
                .required(true)
                .copy(true)
                .help("The Lang Code displayed in the URL"),
            FieldDef::boolean("active"),
            FieldDef::selection(
                "direction",
                SelectionSpec::Static(vec![
                    ("ltr".to_string(), "Left-to-Right".to_string()),
                    ("rtl".to_string(), "Right-to-Left".to_string()),
                ]),
            )
            .required(true)
            .default("ltr"),
            FieldDef::selection("date_format", SelectionSpec::Method("_get_date_format_selection"))
                .string("Date Format")
                .required(true)
                .default("%m/%d/%Y"),
            FieldDef::selection(
                "time_format",
                SelectionSpec::Static(vec![
                    ("%H:%M:%S".to_string(), "13:00:00".to_string()),
                    ("%I:%M:%S %p".to_string(), " 1:00:00 PM".to_string()),
                ]),
            )
            .string("Time Format")
            .required(true)
            .default("%H:%M:%S"),
            FieldDef::selection(
                "week_start",
                SelectionSpec::Static(vec![
                    ("1".to_string(), "Monday".to_string()),
                    ("2".to_string(), "Tuesday".to_string()),
                    ("3".to_string(), "Wednesday".to_string()),
                    ("4".to_string(), "Thursday".to_string()),
                    ("5".to_string(), "Friday".to_string()),
                    ("6".to_string(), "Saturday".to_string()),
                    ("7".to_string(), "Sunday".to_string()),
                ]),
            )
            .string("First Day of Week")
            .required(true)
            .default("7"),
            FieldDef::selection(
                "grouping",
                SelectionSpec::Static(vec![
                    ("[3,0]".to_string(), "International Grouping".to_string()),
                    ("[3,2,0]".to_string(), "Indian Grouping".to_string()),
                ]),
            )
            .string("Separator Format")
            .required(true)
            .default("[3,0]")
            .help("The International Grouping will represent 123456789 to be 123,456,789.00; The Indian Grouping will represent 123456789 to be 12,34,56,789.00"),
            FieldDef::char("decimal_point")
                .string("Decimal Separator")
                .required(true)
                .default(".")
                .trim(false),
            FieldDef::char("thousands_sep")
                .string("Thousands Separator")
                .default(",")
                .trim(false),
            FieldDef::image("flag_image").string("Image"),
            FieldDef::char("flag_image_url").compute("_compute_field_flag_image_url"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = vec![
            Method::new("_get_date_format_selection", _get_date_format_selection),
            Method::new("_compute_field_flag_image_url", _compute_field_flag_image_url)
                .depends(&["code", "flag_image"]),
            Method::new("_check_active", _check_active).constrains(&["active"]),
            Method::new("_check_format", _check_format).constrains(&["time_format", "date_format"]),
            Method::new("_onchange_format", _onchange_format).onchange(&["time_format", "date_format"]),
            Method::new("_register_hook", _register_hook),
            Method::new("_activate_lang", _activate_lang).model(),
            Method::new("_activate_and_install_lang", _activate_and_install_lang).model(),
            Method::new("_create_lang", _create_lang).model(),
            Method::new("install_lang", install_lang).model(),
            Method::new("_get_active_langs", _get_active_langs).model(),
            Method::new("_get_data", _get_data),
            Method::new("_lang_get", _lang_get).model(),
            Method::new("_get_code", _get_code).model(),
            Method::new("get_installed", get_installed).model().readonly(),
            Method::new("_get_active_by", _get_active_by).ormcache("stable", &["field"]),
            Method::new("action_unarchive", action_unarchive),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_unlink_except_default_lang", _unlink_except_default_lang).ondelete(true),
            Method::new("format", format),
            Method::new("action_activate_langs", action_activate_langs),
        ];
        // `ResLang(models.CachedModel)`: the methods inherited from
        // `CachedModel` (`_cached_data`, `_fetch_field`, `exists`, `get_all`).
        methods.extend(models_cached::cached_model_methods());
        methods
    }
}

method! {
    /// `_get_date_format_selection(self)` (res_lang.py:97): the `selection=`
    /// of the `date_format` field.
    async fn _get_date_format_selection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let current_year = date_context_today(recs, None).await?.year();
        let selection = date_format_selection(current_year);
        Ok(Ret::Value(Value::from_vec(
            selection
                .into_iter()
                .map(|(value, label)| Value::Tuple(vec![Value::from(value), Value::from(label)]))
                .collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_compute_field_flag_image_url(self)` (res_lang.py:138,
    /// `@api.depends('code', 'flag_image')`).
    async fn _compute_field_flag_image_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for lang in recs.iter() {
            if lang.get("flag_image").await?.is_truthy() {
                let id = lang.id()?.to_value().to_string();
                lang.set("flag_image_url", v!(format!("/web/image/res.lang/{id}/flag_image")))
                    .await?;
            } else {
                // Python: lang.code.lower().rsplit('_')[-1]
                let code = lang.get("code").await?.to_string();
                let lowered = code.to_lowercase();
                let last_part = lowered.rsplit('_').next().unwrap_or("");
                lang.set("flag_image_url", v!(format!("/base/static/img/country_flags/{last_part}.png")))
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_active(self)` (res_lang.py:162, `@api.constrains('active')`):
    /// do not check during installation.
    async fn _check_active(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().registry().ready && recs.search_count(&v!([]), None).await? == 0 {
            return Err(OdooError::validation("At least one language must be active."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_format(self)` (res_lang.py:168, `@api.constrains('time_format',
    /// 'date_format')`).
    async fn _check_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for lang in recs.iter() {
            let time_format = lang.get("time_format").await?.to_string();
            let date_format = lang.get("date_format").await?.to_string();
            if has_disallowed_pattern(&time_format, &date_format) {
                return Err(OdooError::validation(
                    "Invalid date/time format directive specified. \
                     Please refer to the list of allowed directives, \
                     displayed when you edit a language.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_format(self)` (res_lang.py:178, `@api.onchange('time_format',
    /// 'date_format')`).
    async fn _onchange_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let warning = v!({
            "warning": v!({
                "title": "Using 24-hour clock format with AM/PM can cause issues.",
                "message": "Changing to 12-hour clock format instead.",
                "type": "notification",
            })
        });
        for lang in recs.iter() {
            let date_format = lang.get("date_format").await?.to_string();
            if !date_format.is_empty() && date_format.contains("%H") && date_format.contains("%p") {
                lang.set("date_format", v!(date_format.replace("%H", "%I"))).await?;
                return Ok(Ret::Value(warning));
            }
            let time_format = lang.get("time_format").await?.to_string();
            if !time_format.is_empty() && time_format.contains("%H") && time_format.contains("%p") {
                lang.set("time_format", v!(time_format.replace("%H", "%I"))).await?;
                return Ok(Ret::Value(warning));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_register_hook(self)` (res_lang.py:195): check that there is at least
    /// one active language.
    async fn _register_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.search_count(&v!([]), None).await? == 0 {
            logger().error("No language is active.");
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_activate_lang(self, code)` (res_lang.py:200): activate languages.
    async fn _activate_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.get("code", String::new())?;
        p.done()?;
        let lang = recs
            .with_context(vals! {"active_test": false})
            .search(&v!([v!(["code", "=", code])]), 0, None, None)
            .await?;
        if !lang.is_empty() && !lang.get("active").await?.is_truthy() {
            lang.set("active", true).await?;
        }
        Ok(Ret::Records(lang))
    }
}

method! {
    /// `_activate_and_install_lang(self, code)` (res_lang.py:211): activate
    /// languages and update their translations.
    async fn _activate_and_install_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.get("code", String::new())?;
        p.done()?;
        let lang = recs
            .with_context(vals! {"active_test": false})
            .search(&v!([v!(["code", "=", code])]), 0, None, None)
            .await?;
        if !lang.is_empty() && !lang.get("active").await?.is_truthy() {
            lang.call("action_unarchive", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(lang))
    }
}

method! {
    /// `_create_lang(self, lang, lang_name=None)` (res_lang.py:222): create
    /// the given language and make it active.
    ///
    /// The locale-dependent data cannot be obtained: the Python `locale`
    /// module (`setlocale` / `nl_langinfo` / `localeconv`) has no equivalent
    /// here, and `tools.translate.get_iso_codes` / `get_locales` /
    /// `resetlocale` are not ported. The pure post-processing helpers are
    /// ported (`fix_xa0`, `fix_datetime_format`, `fix_grouping`).
    async fn _create_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _lang: String = p.get("lang", String::new())?;
        let _lang_name: Option<String> = p.opt("lang_name")?;
        p.done()?;
        todo!("TODO(port): res_lang.py:223 uses the Python `locale` module (setlocale/nl_langinfo/localeconv) and tools.translate.get_locales/get_iso_codes, not ported")
    }
}

method! {
    /// `install_lang(self)` (res_lang.py:289): called from
    /// odoo/addons/base/data/res_lang_data.xml to load some language and set
    /// it as the default for every partners. The language is set via
    /// tools.config by the '_initialize_db' method on the 'db' object. This is
    /// a fragile solution and something else should be found.
    async fn install_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // config['load_language'] is a comma-separated list or None
        let load_language = odoo::config::config().get("load_language");
        let lang_code = if load_language.is_truthy() {
            load_language.to_string().split(',').next().unwrap_or("en_US").to_string()
        } else {
            "en_US".to_string()
        };
        // Python: `self._activate_lang(lang_code) or self._create_lang(lang_code)`
        let activated = recs.call("_activate_lang", &[v!(lang_code.clone())], &Object::new()).await?;
        let _lang = match activated {
            Ret::Records(lang) if !lang.is_empty() => lang,
            _ => match recs.call("_create_lang", &[v!(lang_code.clone())], &Object::new()).await? {
                Ret::Records(lang) => lang,
                _ => recs.browse(()),
            },
        };
        let ir_default = recs.model("ir.default");
        let default_value = ir_default
            .call("_get", &[v!("res.partner"), v!("lang")], &Object::new())
            .await?;
        let default_value = match default_value {
            Ret::Value(value) => value,
            _ => null,
        };
        if default_value.is_null() {
            ir_default
                .call("set", &[v!("res.partner"), v!("lang"), v!(lang_code.clone())], &Object::new())
                .await?;
            // set language of main company, created directly by db bootstrap SQL
            let partner = recs.env().company().await?.recs("partner_id").await?;
            if !partner.get("lang").await?.is_truthy() {
                partner.write(vals! {"lang": lang_code}).await?;
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_get_active_langs(self)` (res_lang.py:317): return active languages.
    async fn _get_active_langs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(models_cached::get_all(recs).await?))
    }
}

method! {
    /// `_get_data(self, **kwargs)` (res_lang.py:322): get the language data
    /// for the given field value in kwargs.
    async fn _get_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_rest_args, rest_kwargs) = p.remaining();
        let data = get_data(recs, &rest_kwargs).await?;
        Ok(Ret::Value(data.into_value()))
    }
}

/// `_get_data(self, **kwargs)` (res_lang.py:322): the typed entry point -- get
/// the language data for the given field value in kwargs.
///
/// For example, `get_data(recs, code='en_US')` will return the LangData for
/// the res.lang record whose 'code' field value is 'en_US'. Try to reuse the
/// used ``field_name``: 'id', 'code', 'url_code'.
pub async fn get_data(recs: &Records, kwargs: &Object) -> OdooResult<LangData> {
    let mut items = kwargs.iter();
    let (field_name, field_value) = items
        .next()
        .ok_or_else(|| OdooError::internal("_get_data() expects one field=value keyword argument"))?;
    if items.next().is_some() {
        return Err(OdooError::internal(
            "_get_data() expects exactly one field=value keyword argument",
        ));
    }
    let by_field = get_active_by(recs, field_name).await?;
    Ok(by_field.get(field_value))
}

method! {
    /// `_lang_get(self, code)` (res_lang.py:339): return the language using
    /// this code if it is active.
    async fn _lang_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.get("code", String::new())?;
        p.done()?;
        let cached = recs.call("_cached_data", &[], &Object::new()).await?;
        let cached = match cached {
            Ret::Value(value) => value,
            _ => null,
        };
        let ids = cached.get("id").and_then(Value::as_array).cloned().unwrap_or_default();
        let codes = cached.get("code").and_then(Value::as_array).cloned().unwrap_or_default();
        // trick: since 'code' is unique, this returns at most one record
        let matched: Vec<i64> = ids
            .iter()
            .zip(codes.iter())
            .filter(|(_, value)| value.py_eq(&Value::from(code.as_str())))
            .filter_map(|(id, _)| id.as_i64())
            .collect();
        Ok(Ret::Records(recs.browse(matched)))
    }
}

method! {
    /// `_get_code(self, code)` (res_lang.py:348): return the given language
    /// code if active, else return ``False``.
    async fn _get_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.get("code", String::new())?;
        p.done()?;
        let lang = recs.sudo(true).call("_lang_get", &[v!(code)], &Object::new()).await?;
        let Ret::Records(lang) = lang else {
            return Err(OdooError::internal("_lang_get did not return a recordset"));
        };
        if lang.is_empty() {
            return Ok(Ret::Value(v!(false)));
        }
        let code = lang.get("code").await?;
        if code.is_truthy() {
            Ok(Ret::Value(code))
        } else {
            Ok(Ret::Value(v!(false)))
        }
    }
}

method! {
    /// `get_installed(self)` (res_lang.py:353): return installed languages'
    /// (code, name) pairs sorted by name.
    async fn get_installed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let langs = recs.sudo(true).call("_get_active_langs", &[], &Object::new()).await?;
        let Ret::Records(langs) = langs else {
            return Err(OdooError::internal("_get_active_langs did not return a recordset"));
        };
        let sorted = langs.sorted(Some("name"), false).await?;
        let mut pairs = Vec::with_capacity(sorted.len());
        for lang in sorted.iter() {
            pairs.push(Value::Tuple(vec![lang.get("code").await?, lang.get("name").await?]));
        }
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

method! {
    /// `_get_active_by(self, field)` (res_lang.py:362, `@api.ormcache('field',
    /// cache='stable')`): return a LangDataDict mapping active languages'
    /// **unique** **required** ``self._cached_data_fields`` values to their
    /// LangData. Its items are ordered by languages' names. Try to reuse the
    /// used ``field``: 'id', 'code', 'url_code'.
    ///
    /// The `LangDataDict` cannot travel in a `Ret`; the registered form
    /// returns the mapping as a plain object (the typed helper
    /// [`get_active_by`] is the real entry point).
    async fn _get_active_by(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        p.done()?;
        let dict = get_active_by(recs, &field).await?;
        let mut result = Object::new();
        for (key, data) in dict.iter() {
            result.insert(key.to_string(), data.clone().into_value());
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// `_get_active_by(self, field)` (res_lang.py:362): the typed entry point.
pub async fn get_active_by(recs: &Records, field: &str) -> OdooResult<LangDataDict> {
    let spec = models_cached::cached_spec(recs.model_name()).ok_or_else(|| {
        OdooError::internal(format!("{} does not derive from CachedModel", recs.model_name()))
    })?;
    let mut fnames: Vec<&str> = vec!["id"];
    fnames.extend(spec.cached_data_fields.iter().map(String::as_str));
    if !fnames.contains(&field) {
        return Err(OdooError::user(format!("Field \"{field}\" is not cached")));
    }
    if field == "code" {
        let langs = recs.sudo(true).call("_get_active_langs", &[], &Object::new()).await?;
        let Ret::Records(langs) = langs else {
            return Err(OdooError::internal("_get_active_langs did not return a recordset"));
        };
        let mut data = Vec::new();
        for lang in langs.iter() {
            let mut entry = Object::new();
            for name in &fnames {
                entry.insert(name.to_string(), lang.get(name).await?);
            }
            let code = entry.get("code").cloned().unwrap_or(null);
            data.push((key_of(&code), LangData::new(entry)));
        }
        Ok(LangDataDict::new(data))
    } else {
        // Python: `self.sudo()._get_active_by('code').values()` -- the
        // recursion needs the boxing indirection of an `async fn`
        let by_code = Box::pin(get_active_by(recs, "code")).await?;
        let mut data = Vec::new();
        for lang_data in by_code.values() {
            let key = lang_data.get(field).cloned().unwrap_or(null);
            data.push((key_of(&key), lang_data.clone()));
        }
        Ok(LangDataDict::new(data))
    }
}

method! {
    /// `action_unarchive(self)` (res_lang.py:383).
    async fn action_unarchive(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let activated = recs
            .filtered(|record| Box::pin(async move { Ok(!record.get("active").await?.is_truthy()) }))
            .await?;
        // Python: `res = super(ResLang, activated).action_unarchive()` -- super
        // is bound to the filtered subset
        let res = cx.call_super(&activated, &[], &Object::new()).await?;
        // Automatically load translation
        if !activated.is_empty() {
            let active_lang = Value::from_vec(activated.mapped("code").await?);
            let mods = recs
                .model("ir.module.module")
                .search(&v!([v!(["state", "=", "installed"])]), 0, None, None)
                .await?;
            mods.call("_update_translations", &[active_lang.clone()], &Object::new()).await?;
            recs.model("ir.module.module")
                .call("_load_non_installed_modules_manifest_terms", &[active_lang], &Object::new())
                .await?;
        }
        Ok(res)
    }
}

method! {
    /// `create(self, vals_list)` (res_lang.py:394, `@api.model_create_multi`).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut patched = Vec::with_capacity(vals_list.len());
        for vals in vals_list {
            let mut vals = vals
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("create() expects a list of dicts of values"))?;
            if !vals.get("url_code").is_some_and(Value::is_truthy) {
                // Python: `vals['url_code'] = vals.get('iso_code') or vals['code']`
                let url_code = match vals.get("iso_code") {
                    Some(iso_code) if iso_code.is_truthy() => iso_code.clone(),
                    _ => vals
                        .get("code")
                        .cloned()
                        .ok_or_else(|| OdooError::internal("create() expects a 'code'"))?,
                };
                vals.insert("url_code".to_string(), url_code);
            }
            patched.push(Value::Object(vals));
        }
        cx.call_super(recs, &[Value::from_vec(patched)], &Object::new()).await
    }
}

method! {
    /// `write(self, vals)` (res_lang.py:400).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", null)?;
        p.done()?;
        let lang_codes = recs.mapped("code").await?;
        if let Some(code) = vals.get("code") {
            // Python: `any(code != vals['code'] for code in lang_codes)`
            if lang_codes.iter().any(|lang_code| !lang_code.py_eq(code)) {
                return Err(OdooError::user("Language code cannot be modified."));
            }
        }
        // Python: `if vals.get('active') == False:`
        let active_falsy = vals.get("active").map(|active| active.py_eq(&v!(false))).unwrap_or(false);
        if active_falsy {
            let codes = Value::from_vec(lang_codes.clone());
            let users = recs.model("res.users").with_context(vals! {"active_test": true});
            if users.search_count(&v!([v!(["lang", "in", codes.clone()])]), Some(1)).await? > 0 {
                return Err(OdooError::user(
                    "Cannot deactivate a language that is currently used by users.",
                ));
            }
            let partners = recs.model("res.partner").with_context(vals! {"active_test": true});
            if partners.search_count(&v!([v!(["lang", "in", codes.clone()])]), Some(1)).await? > 0 {
                return Err(OdooError::user(
                    "Cannot deactivate a language that is currently used by contacts.",
                ));
            }
            let users = recs.model("res.users").with_context(vals! {"active_test": false});
            if users.search_count(&v!([v!(["lang", "in", codes.clone()])]), Some(1)).await? > 0 {
                return Err(OdooError::user(
                    "You cannot archive the language in which Odoo was setup as it is used by automated processes.",
                ));
            }
            // delete linked ir.default specifying default partner's language
            recs.model("ir.default")
                .call("discard_values", &[v!("res.partner"), v!("lang"), codes], &Object::new())
                .await?;
        }

        let res = cx.call_super(recs, args, kwargs).await?;
        recs.flush_recordset(Some(&["url_code"])).await?;

        if vals.get("active").is_some_and(Value::is_truthy) {
            // If we activate a lang, set it's url_code to the shortest version
            // if possible
            for long_lang in recs
                .filtered(|lang| {
                    Box::pin(async move {
                        Ok(lang.get("url_code").await?.as_str().is_some_and(|url_code| url_code.contains('_')))
                    })
                })
                .await?
                .iter()
            {
                let code = long_lang.get("code").await?.to_string();
                let short_code = code.split('_').next().unwrap_or("").to_string();
                let short_lang = recs
                    .with_context(vals! {"active_test": false})
                    .search(&v!([v!(["url_code", "=", short_code.clone()])]), 0, Some(1), None)
                    .await?; // url_code is unique
                if !short_lang.is_empty()
                    && !short_lang.get("active").await?.is_truthy()
                    // `code` should always be the long format containing `_` but
                    // there is a plan to change this in the future for `es_419`.
                    // This `and` is about not failing if it's the case one day.
                    && short_lang.get("code").await?.as_str() != Some(short_code.as_str())
                {
                    let code = short_lang.get("code").await?;
                    short_lang.set("url_code", code).await?;
                    long_lang.set("url_code", v!(short_code)).await?;
                }
            }
        }

        Ok(res)
    }
}

method! {
    /// `_unlink_except_default_lang(self)` (res_lang.py:439,
    /// `@api.ondelete(at_uninstall=True)`).
    async fn _unlink_except_default_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for language in recs.iter() {
            let code = language.get("code").await?.to_string();
            if code == "en_US" {
                return Err(OdooError::user("Base Language 'en_US' can not be deleted."));
            }
            let ctx_lang = recs.env().context().get("lang").and_then(Value::as_str);
            if ctx_lang.is_some_and(|ctx_lang| !ctx_lang.is_empty()) && ctx_lang == Some(code.as_str()) {
                return Err(OdooError::user(
                    "You cannot delete the language which is the user's preferred language.",
                ));
            }
            if language.get("active").await?.is_truthy() {
                return Err(OdooError::user(
                    "You cannot delete the language which is Active!\nPlease de-activate the language first.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `format(self, percent, value, grouping=False)` (res_lang.py:450):
    /// Format() will return the language-specific output for float values.
    async fn format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let percent: String = p.get("percent", String::new())?;
        let value: f64 = p.get("value", 0.0)?;
        let grouping: bool = p.get("grouping", false)?;
        p.done()?;
        recs.ensure_one()?;
        if !percent.starts_with('%') {
            return Err(OdooError::internal(
                "format() must be given exactly one %char format specifier",
            ));
        }

        // Python: `formatted = percent % value` runs first, then the language
        // check; `odoo_tools::misc::lang_format` does both the formatting and
        // the grouping (it is the port of this method's logic).
        let active = recs.call("_get_active_langs", &[], &Object::new()).await?;
        let Ret::Records(active) = active else {
            return Err(OdooError::internal("_get_active_langs did not return a recordset"));
        };
        if !active.contains(recs)? {
            let name = recs.get("name").await?.to_string();
            return Err(OdooError::user(format!("The language {name} is not installed.")));
        }
        let lang_info = lang_info_of_record(recs).await?;
        Ok(Ret::Value(Value::from(lang_format(&lang_info, &percent, value, grouping)?)))
    }
}

method! {
    /// `action_activate_langs(self)` (res_lang.py:480): activate the selected
    /// languages.
    async fn action_activate_langs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.call("action_unarchive", &[], &Object::new()).await?;
        let message = "The languages that you selected have been successfully installed. Users can choose their favorite language in their preferences.";
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "display_notification",
            "target": "new",
            "params": v!({
                "message": message,
                "type": "success",
                "sticky": false,
                "next": v!({"type": "ir.actions.act_window_close"}),
            })
        })))
    }
}

// ---------------------------------------------------------------------------
// Module-level functions (res_lang.py:496-544).
// ---------------------------------------------------------------------------

/// `split(l, counts)` (res_lang.py:496).
///
/// ```python
/// >>> split("hello world", [])
/// ['hello world']
/// >>> split("hello world", [1])
/// ['h', 'ello world']
/// >>> split("hello world", [2])
/// ['he', 'llo world']
/// >>> split("hello world", [2,3])
/// ['he', 'llo', ' world']
/// >>> split("hello world", [2,3,0])
/// ['he', 'llo', ' wo', 'rld']
/// >>> split("hello world", [2,-1,3])
/// ['he', 'llo world']
/// ```
pub fn split(l: &str, counts: &[i64]) -> Vec<String> {
    let chars: Vec<char> = l.chars().collect();
    let mut res: Vec<String> = Vec::new();
    let mut position = 0usize;
    // count to use when encoutering a zero
    let mut saved_count = chars.len();
    for count in counts {
        if position >= chars.len() {
            break;
        }
        if *count == -1 {
            break;
        }
        if *count == 0 {
            while position < chars.len() {
                let end = (position + saved_count).min(chars.len());
                res.push(chars[position..end].iter().collect());
                position = end;
            }
            break;
        }
        let end = (position + *count as usize).min(chars.len());
        res.push(chars[position..end].iter().collect());
        position = end;
        saved_count = *count as usize;
    }
    if position < chars.len() {
        res.push(chars[position..].iter().collect());
    }
    res
}

/// `intersperse_pat = re.compile('([^0-9]*)([^ ]*)(.*)')` (res_lang.py:532).
fn intersperse_pat() -> &'static Regex {
    static PAT: OnceLock<Regex> = OnceLock::new();
    PAT.get_or_init(|| Regex::new("([^0-9]*)([^ ]*)(.*)").unwrap())
}

/// `intersperse(string, counts, separator='')` (res_lang.py:534): returns the
/// string with the separators inserted according to ``counts``, and the number
/// of separators added. See the asserts of `test_res_lang.py::test_00_intersperse`
/// for examples.
pub fn intersperse(string: &str, counts: &[i64], separator: &str) -> (String, i64) {
    let caps = intersperse_pat().captures(string).expect("intersperse pattern always matches");
    let left = caps.get(1).map_or("", |m| m.as_str());
    let rest = caps.get(2).map_or("", |m| m.as_str());
    let right = caps.get(3).map_or("", |m| m.as_str());
    let reverse = |s: &str| -> String { s.chars().rev().collect() };
    let mut splits = split(&reverse(rest), counts);
    splits.reverse();
    let pieces: Vec<String> = splits.iter().map(|piece| reverse(piece)).collect();
    let count = if !splits.is_empty() { splits.len() as i64 - 1 } else { 0 };
    (format!("{left}{}{right}", pieces.join(separator)), count)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The doctests of `split` (res_lang.py:499-510).
    #[test]
    fn test_split() {
        assert_eq!(split("hello world", &[]), vec!["hello world"]);
        assert_eq!(split("hello world", &[1]), vec!["h", "ello world"]);
        assert_eq!(split("hello world", &[2]), vec!["he", "llo world"]);
        assert_eq!(split("hello world", &[2, 3]), vec!["he", "llo", " world"]);
        assert_eq!(split("hello world", &[2, 3, 0]), vec!["he", "llo", " wo", "rld"]);
        assert_eq!(split("hello world", &[2, -1, 3]), vec!["he", "llo world"]);
    }

    /// `test_res_lang.py::test_00_intersperse` (the database-free asserts).
    #[test]
    fn test_intersperse() {
        assert_eq!(intersperse("", &[], ""), ("".to_string(), 0));
        assert_eq!(intersperse("0", &[], ""), ("0".to_string(), 0));
        assert_eq!(intersperse("012", &[], ""), ("012".to_string(), 0));
        assert_eq!(intersperse("1", &[], ""), ("1".to_string(), 0));
        assert_eq!(intersperse("12", &[], ""), ("12".to_string(), 0));
        assert_eq!(intersperse("123", &[], ""), ("123".to_string(), 0));
        assert_eq!(intersperse("1234", &[], ""), ("1234".to_string(), 0));
        assert_eq!(intersperse("123456789", &[], ""), ("123456789".to_string(), 0));
        assert_eq!(intersperse("&ab%#@1", &[], ""), ("&ab%#@1".to_string(), 0));

        assert_eq!(intersperse("0", &[], ""), ("0".to_string(), 0));
        assert_eq!(intersperse("0", &[1], ""), ("0".to_string(), 0));
        assert_eq!(intersperse("0", &[2], ""), ("0".to_string(), 0));
        assert_eq!(intersperse("0", &[200], ""), ("0".to_string(), 0));

        assert_eq!(intersperse("12345678", &[1], "."), ("1234567.8".to_string(), 1));
        assert_eq!(intersperse("12345678", &[1], "."), ("1234567.8".to_string(), 1));
        assert_eq!(intersperse("12345678", &[2], "."), ("123456.78".to_string(), 1));
        assert_eq!(intersperse("12345678", &[2, 1], "."), ("12345.6.78".to_string(), 2));
        assert_eq!(intersperse("12345678", &[2, 0], "."), ("12.34.56.78".to_string(), 3));
        assert_eq!(intersperse("12345678", &[-1, 2], "."), ("12345678".to_string(), 0));
        assert_eq!(intersperse("12345678", &[2, -1], "."), ("123456.78".to_string(), 1));
        assert_eq!(intersperse("12345678", &[2, 0, 1], "."), ("12.34.56.78".to_string(), 3));
        assert_eq!(intersperse("12345678", &[2, 0, 0], "."), ("12.34.56.78".to_string(), 3));
        assert_eq!(intersperse("12345678", &[2, 0, -1], "."), ("12.34.56.78".to_string(), 3));
        assert_eq!(intersperse("12345678", &[3, 3, 3, 3], "."), ("12.345.678".to_string(), 2));

        assert_eq!(intersperse("abc1234567xy", &[2], "."), ("abc1234567.xy".to_string(), 1));
        // ... w.r.t. here.
        assert_eq!(intersperse("abc1234567xy8", &[2], "."), ("abc1234567x.y8".to_string(), 1));
        assert_eq!(intersperse("abc12", &[3], "."), ("abc12".to_string(), 0));
        assert_eq!(intersperse("abc12", &[2], "."), ("abc12".to_string(), 0));
        assert_eq!(intersperse("abc12", &[1], "."), ("abc1.2".to_string(), 1));
    }

    /// `_get_date_format_selection` (res_lang.py:97-109) with a fixed year.
    #[test]
    fn test_date_format_selection() {
        let selection = date_format_selection(2026);
        assert_eq!(
            selection[0],
            ("%d/%m/%Y".to_string(), "31/01/2026".to_string())
        );
        assert_eq!(
            selection[2],
            ("%Y/%m/%d".to_string(), "2026/01/31".to_string())
        );
        assert_eq!(
            selection[6],
            ("%d.%m.%Y".to_string(), "31.01.2026".to_string())
        );
        assert_eq!(selection.len(), 9);
    }

    /// `fix_datetime_format` (res_lang.py:251): the DATETIME_FORMATS_MAP
    /// expansions and the unsupported '%-' patterns.
    #[test]
    fn test_fix_datetime_format() {
        assert_eq!(fix_datetime_format("%Y-%m-%d"), "%Y-%m-%d");
        assert_eq!(fix_datetime_format("%D"), "%m/%d/%Y");
        assert_eq!(fix_datetime_format("%C"), "");
        assert_eq!(fix_datetime_format("%T"), "%H:%M:%S");
        assert_eq!(fix_datetime_format("%-d/%-m"), "%d/%m");
        assert_eq!(fix_datetime_format("%e %b"), "%d %b");
        assert_eq!(fix_datetime_format("%R"), "%H:%M");
    }

    /// `fix_xa0` (res_lang.py:243) and `fix_grouping` (res_lang.py:264).
    #[test]
    fn test_fix_xa0_and_grouping() {
        assert_eq!(fix_xa0("\u{00a0}"), "\u{00c2}\u{00a0}");
        assert_eq!(fix_xa0(","), ",");
        assert_eq!(fix_grouping("[3, 0]"), "[3,0]");
        assert_eq!(fix_grouping("[3,2,0]"), "[3,2,0]");
        assert_eq!(fix_grouping("[1; 3]"), "[3,0]");
        assert_eq!(fix_grouping(""), "[3,0]");
    }

    /// `_disallowed_datetime_patterns` (res_lang.py:94) excludes `%y` and
    /// `has_disallowed_pattern` mirrors `_check_format`'s condition.
    #[test]
    fn test_disallowed_datetime_patterns() {
        let patterns = disallowed_datetime_patterns();
        assert!(!patterns.contains(&"%y"));
        assert!(patterns.contains(&"%D"));
        assert!(patterns.contains(&"%C"));
        assert!(has_disallowed_pattern("", "%D %Y")); // %D is disallowed
        assert!(!has_disallowed_pattern("", "%H:%M %p")); // %H/%p are fine
        assert!(!has_disallowed_pattern("%y", "")); // %y was removed from the list
        assert!(!has_disallowed_pattern("%y", "%Y-%m-%d"));
        assert!(!has_disallowed_pattern("", "")); // empty formats are falsy
    }

    /// `LangData`: truthiness is `bool(self.id)`, equality compares the ids,
    /// and the dummy has every key set to `False` (res_lang.py:39-54, 66-71).
    #[test]
    fn test_lang_data() {
        let mut data = Object::new();
        data.insert("id".to_string(), v!(1));
        data.insert("code".to_string(), v!("en_US"));
        data.insert("url_code".to_string(), v!("en"));
        let lang = LangData::new(data);
        assert!(lang.is_truthy());
        assert!(lang.contains("code"));
        assert_eq!(lang.get("code").and_then(Value::as_str), Some("en_US"));
        assert_eq!(lang.len(), 3);

        let mut other = Object::new();
        other.insert("id".to_string(), v!(1));
        other.insert("code".to_string(), v!("something else"));
        // equality compares only the id
        assert_eq!(lang, LangData::new(other));

        let dummy = LangData::dummy_like(&lang);
        assert!(!dummy.is_truthy());
        assert!(dummy.contains("url_code"));
        assert!(!dummy.contains("direction"));
        for key in dummy.keys() {
            assert!(!dummy.get(key).unwrap().is_truthy(), "{key}");
        }
    }

    /// `LangDataDict`: the dummy fallback of missing keys and the key
    /// canonicalization (`42` and `"42"` are different keys).
    #[test]
    fn test_lang_data_dict() {
        let mut data = Object::new();
        data.insert("id".to_string(), v!(1));
        data.insert("code".to_string(), v!("en_US"));
        let lang = LangData::new(data);
        let mut dict = LangDataDict::default();
        dict.insert(&v!(1), lang.clone());
        dict.insert(&v!("en_US"), lang.clone());
        assert_eq!(dict.len(), 2);
        assert!(dict.contains(&v!(1)));
        assert!(!dict.contains(&v!(2)));
        // numeric key lookup
        assert_eq!(dict.get(&v!(1)), lang);
        // string key lookup
        assert_eq!(dict.get(&v!("en_US")), lang);
        // missing key: the dummy (every key False, bool(id) is False)
        let dummy = dict.get(&v!(2));
        assert!(!dummy.is_truthy());
        assert!(dummy.contains("code"));
        // an int key and a string key with the same digits are different
        assert!(dict.contains(&v!("en_US")));
        assert!(!dict.contains(&v!("1")));
    }
}
