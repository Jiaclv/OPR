//! Port of `odoo/addons/html_editor/models/ir_qweb_fields.py` (unit
//! html_editor-mdl-diff_utils): the web_editor-context rendering metadata
//! (`attributes`) and the "convert values back to Odoo models" half of the
//! QWeb field converters (`from_html`).
//!
//! The argument crossing conventions (the Python passes objects a `Value`
//! cannot carry — contract §14; they must agree with the ir.qweb engine once
//! the units base-ir-qweb* port it, see the status file):
//!
//! * `record` — the `[model_name, id]` pair the ported widget methods use
//!   ([`record_arg`], the convention of the web-extensions unit);
//! * `field` — the field NAME (the engine has it at hand; the port resolves it
//!   on `self.env[model]._fields[name]`, which is what the Python object is);
//! * `element` — the HTML serialization of the element, parsed with
//!   [`html_to_text::element_from_html`] (the `lxml.html.fromstring`
//!   stand-in);
//! * `model` — the model name string, as in Python.
//!
//! `attributes` calls `super().attributes(...)` through the method chain: the
//! base implementation belongs to the base-ir-qweb-render unit (its `record`
//! seam is the same convention).

use std::sync::{Arc, LazyLock};

use chrono::NaiveDateTime;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldArgs, FieldDef, FieldType};
use odoo_orm::identifiers::Id;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_tools::mail::dom_serialize;
use odoo_tools::misc::{babel_locale_parse, format_ldml_datetime, posix_to_ldml, LangInfo};
use regex::Regex;

use html_to_text::html_to_text;

#[path = "ir_qweb_fields/html_to_text.rs"]
pub mod html_to_text;

/// `REMOTE_CONNECTION_TIMEOUT` (ir_qweb_fields.py:30) — in seconds.
pub const REMOTE_CONNECTION_TIMEOUT: f64 = 2.5;

// logger = logging.getLogger(__name__) — the module logs one warning and one
// error (the image loaders).
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.html_editor.ir_qweb_fields")
}

//
// Shared helpers.
//

/// Extract a `Value` result from a dynamic model call (recordsets cross the
/// boundary as ids, like over RPC — docs/ORM_DESIGN.md §14).
async fn call_value(recs: &Records, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(records) => Ok(Value::from(records.int_ids()?)),
    }
}

/// The result of `misc.get_lang(self.env, lang_code)` (misc.py:1277), inlined
/// because the odoo-tools port of `get_lang` is itself a `todo!()`: it needs
/// `env['res.lang']` and `env.user`. Returns the `LangData`-shaped dict of the
/// chosen language (the `res.lang._get_data(code=...)` result).
async fn get_lang_data(recs: &Records, lang_code: Option<&str>) -> OdooResult<Object> {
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
    // if lang_code and lang_code in langs: lang = lang_code
    if let Some(lang_code) = lang_code {
        if codes.iter().any(|code| code == lang_code) {
            lang = lang_code.to_string();
        }
    } else {
        // elif (context_lang := env.context.get('lang')) in langs: lang = ...
        if let Some(context_lang) = recs.env().context().get("lang").and_then(Value::as_str) {
            if codes.iter().any(|code| code == context_lang) {
                lang = context_lang.to_string();
            } else {
                // elif (company_lang := env.user.with_context(lang='en_US')
                //       .company_id.partner_id.lang) in langs: lang = ...
                let user = recs.env().user().with_context(vals!({"lang": "en_US"}));
                let company_lang = user
                    .recs("company_id")
                    .await?
                    .recs("partner_id")
                    .await?
                    .get("lang")
                    .await?;
                if let Some(company_lang) = company_lang.as_str() {
                    if codes.iter().any(|code| code == company_lang) {
                        lang = company_lang.to_string();
                    }
                }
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

/// `self.user_lang()` reduced to the [`LangInfo`] the formatting helpers take:
/// `get_lang(self.env)` (no lang_code).
async fn lang_info(recs: &Records) -> OdooResult<LangInfo> {
    lang_info_from(&get_lang_data(recs, None).await?)
}

/// `get_lang(self.env, self.env.user.lang)` — the lang of the user, falling
/// back like `misc.get_lang`.
async fn user_lang_info(recs: &Records) -> OdooResult<LangInfo> {
    let lang_code = recs.env().user().get("lang").await?;
    let lang_code = lang_code.as_str().map(String::from);
    lang_info_from(&get_lang_data(recs, lang_code.as_deref()).await?)
}

/// The `record` argument of the `attributes` methods: the ir.qweb engine
/// passes a `[model_name, id]` pair (a recordset cannot travel through
/// `call`, contract §14); the method browses it in the current environment.
async fn record_arg(recs: &Records, value: &Value) -> OdooResult<Records> {
    let pair = value.as_slice().ok_or_else(|| {
        OdooError::internal(format!(
            "the record reference of an ir.qweb field widget must be a [model_name, id] pair, got {}",
            value.py_repr()
        ))
    })?;
    let model_name = pair
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the record reference has no model name"))?;
    let id = pair
        .get(1)
        .ok_or_else(|| OdooError::internal("the record reference has no id"))?;
    let id = Id::from_value(id)?;
    Ok(recs.env().model(model_name).browse(vec![id]))
}

/// The `field` argument of the `from_html` methods: the field NAME, resolved
/// on `self.env[model]._fields[name]` (the Python passes the `FieldDef`
/// object; the engine has the name at hand and the object is derivable).
fn field_arg(recs: &Records, model: &str, field_value: &Value) -> OdooResult<FieldDef> {
    let field_name = field_value.as_str().ok_or_else(|| {
        OdooError::internal(format!(
            "the field argument must be the field name, got {}",
            field_value.py_repr()
        ))
    })?;
    let model_recs = recs.env().try_model(model)?;
    // record._fields[field_name] — a missing field is the Python KeyError
    model_recs
        .class()
        .fields
        .get(field_name)
        .cloned()
        .ok_or_else(|| {
            OdooError::internal(format!("KeyError: {field_name:?}"))
        })
}

/// The `options` argument of the `attributes` methods: the dict, or an empty
/// dict when absent (the Python `options[...]` `KeyError` comes later, on the
/// specific key the code reads).
fn options_arg(value: Value) -> OdooResult<Object> {
    match value {
        Value::Object(options) => Ok(options),
        other => Err(OdooError::internal(format!(
            "TypeError: options must be a dict, got {}",
            other.py_repr()
        ))),
    }
}

/// The attributes dict a `super().attributes(...)` call returns.
fn attrs_from_super(ret: OdooResult<Ret>) -> OdooResult<Object> {
    match ret? {
        Ret::Value(Value::Object(attrs)) => Ok(attrs),
        _ => Err(OdooError::internal("attributes must return a dict")),
    }
}

//
// The converter models.
//

/// `IrQweb` (`models.AbstractModel`, `_inherit = 'ir.qweb'`): IrQweb object
/// for rendering editor stuff.
pub struct IrQweb;

impl ModelDef for IrQweb {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compile_directive_placeholder", _compile_directive_placeholder),
            // order and ignore
            Method::new("_directives_eval_order", _directives_eval_order),
        ]
    }
}

odoo_orm::method! {
    /// `_compile_directive_placeholder(self, el, compile_context, indent)`
    /// (ir_qweb_fields.py:40): rename the `t-placeholder` attribute into
    /// `t-att-placeholder`.
    ///
    /// The Python mutates the lxml element of the compile tree in place (and
    /// the compile context carries the compile state) — neither crosses a
    /// dynamic call, so the QWeb compile engine (units base-ir-qweb /
    /// base-ir-qweb-2) must define the seam first.
    async fn _compile_directive_placeholder(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _el: Value = p.get("el", null)?;
        let _compile_context: Value = p.get("compile_context", null)?;
        let _indent: Value = p.get("indent", null)?;
        p.done()?;
        todo!(
            "TODO(port): ir_qweb_fields.py:40 mutates the compiled lxml element in place \
             (and reads the compile context); the QWeb compile engine (units base-ir-qweb*) \
             must define how they cross a dynamic call"
        )
    }
}

odoo_orm::method! {
    /// `_directives_eval_order(self)` (ir_qweb_fields.py:46): insert the
    /// `placeholder` directive before `att`, which may rely on static
    /// attributes (`string`) that `att` clears.
    async fn _directives_eval_order(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        // directives = super()._directives_eval_order()
        let directives = cx.call_super(recs, args, kwargs).await?;
        let mut directives = match directives {
            Ret::Value(Value::Array(items)) => items
                .iter()
                .filter_map(|item| item.as_str().map(String::from))
                .collect::<Vec<String>>(),
            Ret::Value(other) => {
                return Err(OdooError::internal(format!(
                    "_directives_eval_order must return a list of strings, got {}",
                    other.py_repr()
                )))
            }
            Ret::None => Vec::new(),
            Ret::Records(records) => records.int_ids()?.iter().map(|id| id.to_string()).collect(),
        };
        // index = directives.index('att') - 1
        let index = directives
            .iter()
            .position(|directive| directive == "att")
            .ok_or_else(|| OdooError::internal("ValueError: 'att' is not in list"))?
            as i64
            - 1;
        // directives.insert(index, 'placeholder') — Python insert clamps
        // negative positions from the end
        let position = if index < 0 {
            (directives.len() as i64 + index).clamp(0, directives.len() as i64) as usize
        } else {
            index.min(directives.len() as i64) as usize
        };
        directives.insert(position, "placeholder".to_string());
        Ok(Ret::Value(Value::from(directives)))
    }
}

/// `IrQwebField` (`models.AbstractModel`, `_name = _inherit = 'ir.qweb.field'`):
/// Qweb Field.
pub struct IrQwebField;

impl ModelDef for IrQwebField {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = _inherit = ['ir.qweb.field']`: a redefinition
        ModelMeta {
            inherit: vec!["ir.qweb.field".to_string()],
            ..ModelMeta::new("ir.qweb.field")
        }
        .description("Qweb Field")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", field_attributes).model(),
            Method::new("value_from_string", value_from_string),
            // @api.model
            Method::new("from_html", field_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:66): the placeholder attribute and the translation
    /// state of the field.
    ///
    /// The `record` argument crosses as its `[model_name, id]` reference (see
    /// the module doc).
    async fn field_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let record = record_arg(recs, &record_value).await?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // field = record._fields[field_name]
        let field = record.class().fields.get(&field_name).ok_or_else(|| {
            OdooError::internal(format!("KeyError: {field_name:?}"))
        })?;

        // placeholder = options.get('placeholder') or getattr(field, 'placeholder', None)
        // (the port's FieldDef has no placeholder slot — the attribute falls
        // back on None, like `getattr` on a field without one)
        let placeholder = options.get("placeholder").cloned().unwrap_or(null);
        if placeholder.is_truthy() {
            attrs.insert("placeholder".to_string(), placeholder);
        }

        // if options['translate'] and field.type in ('char', 'text'): ...
        let translate = options.get("translate").ok_or_else(|| {
            OdooError::internal("KeyError: 'translate'")
        })?;
        if translate.is_truthy() && matches!(field.ty, FieldType::Char | FieldType::Text) {
            // lang = record.env.lang or 'en_US'
            let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
            // base_lang = record._get_base_lang()
            let base_lang = record._get_base_lang()?;
            let translation_state = if lang == base_lang {
                "translated"
            } else {
                // base_value = record.with_context(lang=base_lang)[field_name]
                let base_value = record
                    .with_context(vals!({"lang": base_lang}))
                    .get(&field_name)
                    .await?;
                // value = record[field_name]
                let value = record.get(&field_name).await?;
                if base_value.py_eq(&value) {
                    "to_translate"
                } else {
                    // translations = record._get_stored_translations(field_name)
                    // translation_state = (
                    //     'translated'
                    //     if not translations or lang in dict(translations)
                    //     else 'to_translate')
                    let translations = record._get_stored_translations(&field_name).await?;
                    match translations {
                        None => "translated",
                        Some(translations) if translations.is_empty() => "translated",
                        Some(translations) if translations.contains_key(&lang) => "translated",
                        _ => "to_translate",
                    }
                }
            };
            attrs.insert("data-oe-translation-state".to_string(), v!(translation_state));
        }

        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `value_from_string(self, value)` (ir_qweb_fields.py:95).
    async fn value_from_string(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let value: Value = p.get("value", null)?;
        p.done()?;
        Ok(Ret::Value(value))
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:99)
    /// — the base converter: the text content of the element.
    ///
    /// The `element` crosses as its HTML serialization (see the module doc).
    async fn field_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // return self.value_from_string(element.text_content().strip()) or False
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        Ok(Ret::Value(if value.is_empty() {
            Value::Bool(false)
        } else {
            Value::from(value)
        }))
    }
}

/// `IrQwebFieldInteger` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.integer'`): Qweb Field Integer.
pub struct IrQwebFieldInteger;

impl ModelDef for IrQwebFieldInteger {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.integer".to_string()],
            ..ModelMeta::new("ir.qweb.field.integer")
        }
        .description("Qweb Field Integer")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("from_html", integer_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:109).
    async fn integer_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // lang = self.user_lang()
        let lang = lang_info(recs).await?;
        // value = element.text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        // return int(value.replace(lang.thousands_sep or '', ''))
        let cleaned = value.replace(
            if lang.thousands_sep.is_empty() { "" } else { &lang.thousands_sep },
            "",
        );
        let parsed = cleaned.trim().parse::<i64>().map_err(|_| {
            OdooError::internal(format!(
                "ValueError: invalid literal for int() with base 10: {cleaned:?}"
            ))
        })?;
        Ok(Ret::Value(Value::from(parsed)))
    }
}

/// `IrQwebFieldFloat` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.float'`): Qweb Field Float.
pub struct IrQwebFieldFloat;

impl ModelDef for IrQwebFieldFloat {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.float".to_string()],
            ..ModelMeta::new("ir.qweb.field.float")
        }
        .description("Qweb Field Float")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("from_html", float_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:121).
    async fn float_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // lang = self.user_lang()
        let lang = lang_info(recs).await?;
        // value = element.text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        // return float(value.replace(lang.thousands_sep or '', '')
        //                   .replace(lang.decimal_point, '.'))
        let cleaned = value
            .replace(
                if lang.thousands_sep.is_empty() { "" } else { &lang.thousands_sep },
                "",
            )
            .replace(&lang.decimal_point, ".");
        let parsed = cleaned.trim().parse::<f64>().map_err(|_| {
            OdooError::internal(format!(
                "ValueError: could not convert string to float: {cleaned:?}"
            ))
        })?;
        Ok(Ret::Value(Value::from(parsed)))
    }
}

/// `IrQwebFieldMany2one` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.many2one'`): Qweb Field Many to One.
pub struct IrQwebFieldMany2one;

impl ModelDef for IrQwebFieldMany2one {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.many2one".to_string()],
            ..ModelMeta::new("ir.qweb.field.many2one")
        }
        .description("Qweb Field Many to One")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", many2one_attributes).model(),
            // @api.model
            Method::new("from_html", many2one_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:134): the branding attributes of a many2one.
    async fn many2one_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let record = record_arg(recs, &record_value).await?;
        // field = record._fields[field_name]
        let field = record.class().fields.get(&field_name).ok_or_else(|| {
            OdooError::internal(format!("KeyError: {field_name:?}"))
        })?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // if options.get('inherit_branding'): ...
        if options.get("inherit_branding").is_some_and(Value::is_truthy) {
            // many2one = record[field_name]
            let many2one = record.get(&field_name).await?;
            if many2one.is_truthy() {
                // attrs['data-oe-many2one-id'] = many2one.id
                // attrs['data-oe-many2one-model'] = many2one._name
                let comodel = field.comodel().unwrap_or_default().to_string();
                attrs.insert("data-oe-many2one-id".to_string(), many2one.clone());
                attrs.insert("data-oe-many2one-model".to_string(), Value::from(comodel));
            }
            // if options.get('null_text'): ...
            if options.get("null_text").is_some_and(Value::is_truthy) {
                attrs.insert("data-oe-many2one-allowreset".to_string(), Value::Int(1));
                if !many2one.is_truthy() {
                    // attrs['data-oe-many2one-model'] =
                    //     record._fields[field_name].comodel_name
                    let comodel = field.comodel().unwrap_or_default().to_string();
                    attrs.insert("data-oe-many2one-model".to_string(), Value::from(comodel));
                }
            }
            // domain = field._description_domain(self.env)
            // if isinstance(domain, str): domain = []
            // attrs['data-oe-many2one-domain'] = json_safe.dumps(domain)
            let domain = match &field.args {
                FieldArgs::Many2one { domain, .. } => match domain {
                    odoo_orm::fields::DomainSpec::Static(value) => value.clone(),
                    // a string domain cannot be evaluated here — the Python
                    // isinstance check replaces it with an empty list
                    odoo_orm::fields::DomainSpec::Expr(_) => v!([]),
                    odoo_orm::fields::DomainSpec::None => v!([]),
                    odoo_orm::fields::DomainSpec::Callable(_) => {
                        return Err(OdooError::internal(
                            "TypeError: Object of type function is not JSON serializable (the field has a callable domain)",
                        ))
                    }
                },
                _ => v!([]),
            };
            attrs.insert(
                "data-oe-many2one-domain".to_string(),
                Value::from(odoo_tools::json::scriptsafe.dumps(&domain).as_str().to_string()),
            );
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:153):
    /// write the new id of the many2one on the record (and return None).
    async fn many2one_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let field_value: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        let (dom, root) = html_to_text::element_from_html(&element)?;
        let attribute = |name: &str| -> OdooResult<String> {
            // element.get('data-oe-...') — a missing attribute is the Python
            // TypeError of `self.env[None]` / `int(None)`
            dom.attr(root, name).map(String::from).ok_or_else(|| {
                OdooError::internal(format!(
                    "TypeError: the element has no {name:?} attribute"
                ))
            })
        };

        // Model = self.env[element.get('data-oe-model')]
        let model_recs = recs.env().try_model(&attribute("data-oe-model")?)?;
        // id = int(element.get('data-oe-id'))
        let id = attribute("data-oe-id")?
            .trim()
            .parse::<i64>()
            .map_err(|_| OdooError::internal("ValueError: invalid literal for int() with base 10"))?;
        // M2O = self.env[field.comodel_name]
        let field = field_arg(recs, &model, &field_value)?;
        let comodel = field.comodel().unwrap_or_default().to_string();
        let m2o = recs.env().try_model(&comodel)?;
        // field_name = element.get('data-oe-field')
        let field_name = attribute("data-oe-field")?;
        // many2one_id = int(element.get('data-oe-many2one-id'))
        let many2one_id = attribute("data-oe-many2one-id")?
            .trim()
            .parse::<i64>()
            .map_err(|_| OdooError::internal("ValueError: invalid literal for int() with base 10"))?;

        // allow_reset = element.get('data-oe-many2one-allowreset')
        // if allow_reset and not many2one_id:
        //     # Reset the id of the many2one
        //     Model.browse(id).write({field_name: False})
        //     return None
        let allow_reset = dom
            .attr(root, "data-oe-many2one-allowreset")
            .map(String::from)
            .is_some_and(|reset| !reset.is_empty());
        // the write values are `{field_name: ...}` — the field name is
        // dynamic, so the dict is built by hand (the `vals!` keys are
        // literals)
        if allow_reset && many2one_id == 0 {
            // Reset the id of the many2one
            let mut vals = Object::new();
            vals.insert(field_name.clone(), Value::Bool(false));
            model_recs
                .browse(vec![Id::Db(id)])
                .write(vals)
                .await?;
            return Ok(Ret::None);
        }

        // record = many2one_id and M2O.browse(many2one_id)
        // if record and record.exists():
        //     # save the new id of the many2one
        //     Model.browse(id).write({field_name: many2one_id})
        if many2one_id != 0 {
            let record = m2o.browse(vec![Id::Db(many2one_id)]);
            if !record.exists().await?.is_empty() {
                // save the new id of the many2one
                let mut vals = Object::new();
                vals.insert(field_name.clone(), Value::from(many2one_id));
                model_recs
                    .browse(vec![Id::Db(id)])
                    .write(vals)
                    .await?;
            }
        }

        Ok(Ret::None)
    }
}

/// `IrQwebFieldContact` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.contact'`): Qweb Field Contact.
pub struct IrQwebFieldContact;

impl ModelDef for IrQwebFieldContact {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.contact".to_string()],
            ..ModelMeta::new("ir.qweb.field.contact")
        }
        .description("Qweb Field Contact")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", contact_attributes).model(),
            // @api.model
            Method::new("get_record_to_html", get_record_to_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:180): the contact options of the branding.
    async fn contact_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let _record = record_arg(recs, &record_value).await?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // if options.get('inherit_branding'):
        //     attrs['data-oe-contact-options'] = json.dumps(options)
        if options.get("inherit_branding").is_some_and(Value::is_truthy) {
            attrs.insert(
                "data-oe-contact-options".to_string(),
                Value::from(
                    odoo_tools::json::scriptsafe
                        .dumps(&Value::Object(options))
                        .as_str()
                        .to_string(),
                ),
            );
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `@api.model get_record_to_html(self, contact_ids, options=None)`
    /// (ir_qweb_fields.py:187): helper to call the rendering of contact field.
    ///
    /// The Python passes the searched partner recordset to
    /// `self.value_to_html(value, ...)` — a recordset cannot cross the
    /// dynamic call (contract §14), and the base `value_to_html` of the
    /// contact converter is itself waiting on the engine protocol (unit
    /// base-ir-qweb-render).
    async fn get_record_to_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let contact_ids: Value = p.get("contact_ids", v!([]))?;
        let _options: Value = p.opt("options")?.unwrap_or(null);
        p.done()?;
        let _ = contact_ids;
        todo!(
            "TODO(port): ir_qweb_fields.py:189 passes a recordset to \
             ir.qweb.field.contact.value_to_html (record protocol, unit base-ir-qweb-render)"
        )
    }
}

/// `IrQwebFieldDate` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.date'`): Qweb Field Date.
pub struct IrQwebFieldDate;

impl ModelDef for IrQwebFieldDate {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.date".to_string()],
            ..ModelMeta::new("ir.qweb.field.date")
        }
        .description("Qweb Field Date")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", date_attributes).model(),
            // @api.model
            Method::new("from_html", date_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:198): the original value of the date, formatted.
    async fn date_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let record = record_arg(recs, &record_value).await?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // if options.get('inherit_branding'): ...
        if options.get("inherit_branding").is_some_and(Value::is_truthy) {
            // attrs['data-oe-original'] = record[field_name]
            let original = record.get(&field_name).await?;
            attrs.insert("data-oe-original".to_string(), original.clone());

            // if record._fields[field_name].type == 'datetime':
            //     attrs = self.env['ir.qweb.field.datetime'].attributes(
            //         record, field_name, options, values)
            //     attrs['data-oe-type'] = 'datetime'
            //     return attrs
            if record.class().fields.get(&field_name).map(|field| field.ty) == Some(FieldType::Datetime) {
                let datetime_attrs = call_value(
                    &recs.model("ir.qweb.field.datetime"),
                    "attributes",
                    &[
                        record_value,
                        Value::from(field_name.as_str()),
                        Value::Object(options),
                        values.unwrap_or(null),
                    ],
                    &Object::new(),
                )
                .await?;
                let mut attrs = datetime_attrs.as_object().cloned().ok_or_else(|| {
                    OdooError::internal("attributes did not return a dict")
                })?;
                attrs.insert("data-oe-type".to_string(), v!("datetime"));
                return Ok(Ret::Value(Value::Object(attrs)));
            }

            // lg = get_lang(self.env, self.env.user.lang)
            // locale = babel_locale_parse(lg.code)
            // babel_format = value_format = posix_to_ldml(lg.date_format, locale=locale)
            let lg = user_lang_info(recs).await?;
            let locale = babel_locale_parse(Some(&lg.code));
            let babel_format = posix_to_ldml(&lg.date_format, &locale)?;
            let mut value_format = babel_format.clone();

            // if record[field_name]:
            //     date = fields.Date.from_string(record[field_name])
            //     value_format = babel.dates.format_date(date, format=babel_format, locale=locale)
            if original.is_truthy() {
                let date = odoo_orm::fields_temporal::date_from_string(&original)?
                    .ok_or_else(|| OdooError::internal("ValueError: the field value is not a date"))?;
                // babel without CLDR data: the English month/day names of the
                // LDML formatter (the documented odoo-tools fallback)
                value_format =
                    format_ldml_datetime(date.and_hms_opt(0, 0, 0).expect("midnight"), &babel_format);
            }

            attrs.insert("data-oe-original-with-format".to_string(), Value::from(value_format));
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:220).
    ///
    /// The Python `datetime.strptime(value, lg.date_format)` is ported with
    /// `chrono`'s strftime parser (the same numeric directives; the English
    /// month names of the C locale).
    async fn date_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // value = element.text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        if value.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        // lg = get_lang(self.env, self.env.user.lang)
        // date = datetime.strptime(value, lg.date_format)
        let lg = user_lang_info(recs).await?;
        let date = chrono::NaiveDate::parse_from_str(&value, &lg.date_format).map_err(|_| {
            OdooError::internal(format!(
                "ValueError: time data {value:?} does not match format {format:?}",
                format = lg.date_format,
            ))
        })?;

        // return fields.Date.to_string(date)
        Ok(Ret::Value(
            odoo_orm::fields_temporal::date_to_string(&Value::Date(date))?,
        ))
    }
}

/// `IrQwebFieldDatetime` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.datetime'`): Qweb Field Datetime.
pub struct IrQwebFieldDatetime;

impl ModelDef for IrQwebFieldDatetime {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.datetime".to_string()],
            ..ModelMeta::new("ir.qweb.field.datetime")
        }
        .description("Qweb Field Datetime")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", datetime_attributes).model(),
            // @api.model
            Method::new("from_html", datetime_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:236): the original value of the datetime, converted
    /// to the user timezone and formatted.
    async fn datetime_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let record = record_arg(recs, &record_value).await?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // if options.get('inherit_branding'): ...
        if options.get("inherit_branding").is_some_and(Value::is_truthy) {
            // value = record[field_name]
            let mut value = record.get(&field_name).await?;

            // lg = get_lang(self.env, self.env.user.lang)
            // locale = babel_locale_parse(lg.code)
            // babel_format = value_format = posix_to_ldml(
            //     '%s %s' % (lg.date_format, lg.time_format), locale=locale)
            let lg = user_lang_info(recs).await?;
            let locale = babel_locale_parse(Some(&lg.code));
            let babel_format =
                posix_to_ldml(&format!("{} {}", lg.date_format, lg.time_format), &locale)?;
            let mut value_format = babel_format.clone();
            // tz = record.env.context.get('tz') or self.env.user.tz
            let context_tz = record.env().context().get("tz").cloned().unwrap_or(null);
            let tz = if context_tz.is_truthy() {
                context_tz
            } else {
                record.env().user().get("tz").await?
            };

            // if isinstance(value, str):
            //     value = fields.Datetime.from_string(value)
            if value.as_str().is_some() {
                value = odoo_orm::fields_temporal::datetime_from_string(&value)?
                    .map(Value::from)
                    .unwrap_or(Value::Bool(false));
            }

            // if value:
            //     # convert from UTC (server timezone) to user timezone
            //     value = fields.Datetime.context_timestamp(
            //         self.with_context(tz=tz), timestamp=value)
            //     value_format = babel.dates.format_datetime(value, format=babel_format, locale=locale)
            //     value = fields.Datetime.to_string(value)
            if value.is_truthy() {
                let timestamp = value.as_datetime().ok_or_else(|| {
                    OdooError::internal("TypeError: the field value is not a datetime")
                })?;
                let tz_recs = recs.with_context(vals!({"tz": tz.clone()}));
                let localized = odoo_orm::fields_temporal::datetime_context_timestamp(&tz_recs, timestamp)
                    .await?;
                let local = localized.naive_local();
                value_format = format_ldml_datetime(local, &babel_format);
                value = odoo_orm::fields_temporal::datetime_to_string(&Value::from(local))?;
            }

            attrs.insert("data-oe-original".to_string(), value);
            attrs.insert("data-oe-original-with-format".to_string(), Value::from(value_format));
            attrs.insert("data-oe-original-tz".to_string(), tz);
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:262).
    ///
    /// The Python `datetime.strptime(value, datetime_format)` is ported with
    /// `chrono`'s strftime parser, and the `ZoneInfo(tz_name).astimezone(UTC)`
    /// conversion with the patched zoneinfo resolver of odoo-tools.
    async fn datetime_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // value = element.text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        if value.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        // parse from string to datetime
        // lg = get_lang(self.env, self.env.user.lang)
        let lg = user_lang_info(recs).await?;
        let datetime_format = format!("{} {}", lg.date_format, lg.time_format);
        let dt: NaiveDateTime = chrono::NaiveDateTime::parse_from_str(&value, &datetime_format)
            .map_err(|_| {
                // raise ValidationError(_("The datetime %(value)s does not match
                //     the format %(format)s", value=value, format=datetime_format))
                OdooError::validation(format!(
                    "The datetime {value} does not match the format {datetime_format}"
                ))
            })?;

        // convert back from user's timezone to UTC
        // tz_name = element.attrib.get('data-oe-original-tz') or self.env.context.get('tz')
        //     or self.env.user.tz
        let attr_tz = dom.attr(root, "data-oe-original-tz").map(String::from);
        let context_tz = recs
            .env()
            .context()
            .get("tz")
            .and_then(Value::as_str)
            .map(String::from);
        let user_tz = recs.env().user().get("tz").await?;
        let user_tz = user_tz.as_str().map(String::from);
        let tz_name = attr_tz.or(context_tz).or(user_tz);
        let mut dt = dt;
        if let Some(tz_name) = tz_name.filter(|name| !name.is_empty()) {
            let converted = odoo_tools::_monkeypatches::zoneinfo::resolve_timezone(&tz_name)
                .and_then(|tz| {
                    // dt.replace(tzinfo=ZoneInfo(tz_name)).astimezone(UTC)
                    // (the earliest offset, like the Python fold=0 default)
                    dt.and_local_timezone(tz)
                        .earliest()
                        .map(|dt| dt.with_timezone(&chrono::Utc).naive_utc())
                });
            match converted {
                Some(converted) => dt = converted,
                None => {
                    // logger.warning(
                    //     "Failed to convert the value for a field of the model"
                    //     " %s back from the user's timezone (%s) to UTC",
                    //     model, tz_name, exc_info=True)
                    _logger().warning(format!(
                        "Failed to convert the value for a field of the model \
                         {model} back from the user's timezone ({tz_name}) to UTC"
                    ));
                }
            }
        }

        // format back to string
        // return fields.Datetime.to_string(dt)
        Ok(Ret::Value(
            odoo_orm::fields_temporal::datetime_to_string(&Value::from(dt))?,
        ))
    }
}

/// `IrQwebFieldText` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.text'`): Qweb Field Text.
pub struct IrQwebFieldText;

impl ModelDef for IrQwebFieldText {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.text".to_string()],
            ..ModelMeta::new("ir.qweb.field.text")
        }
        .description("Qweb Field Text")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("from_html", text_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:297):
    /// `html_to_text(element)`.
    async fn text_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(html_to_text(&element)?)))
    }
}

/// `IrQwebFieldSelection` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.selection'`): Qweb Field Selection.
pub struct IrQwebFieldSelection;

impl ModelDef for IrQwebFieldSelection {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.selection".to_string()],
            ..ModelMeta::new("ir.qweb.field.selection")
        }
        .description("Qweb Field Selection")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("from_html", selection_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:307):
    /// the selection value of the label the element shows.
    async fn selection_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let field_value: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // value = element.text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        // selection = field.get_description(self.env)['selection']
        let field = field_arg(recs, &model, &field_value)?;
        let model_recs = recs.env().try_model(&model)?;
        let selection =
            odoo_orm::fields_selection::selection_description_selection(&field, &model_recs).await?;
        // for k, v in selection:
        //     if value == v: return k
        for (key, label) in &selection {
            if value == *label {
                return Ok(Ret::Value(Value::from(key.as_str())));
            }
        }

        // raise ValueError("No value found for label %s in selection %s" % (
        //     value, selection))
        let items: Vec<String> = selection
            .iter()
            .map(|(key, label)| {
                Value::Tuple(vec![Value::from(key.as_str()), Value::from(label.as_str())]).py_repr()
            })
            .collect();
        Err(OdooError::internal(format!(
            "No value found for label {value:?} in selection [{}]",
            items.join(", ")
        )))
    }
}

/// `IrQwebFieldHtml` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.html'`): Qweb Field HTML.
pub struct IrQwebFieldHtml;

impl ModelDef for IrQwebFieldHtml {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.html".to_string()],
            ..ModelMeta::new("ir.qweb.field.html")
        }
        .description("Qweb Field HTML")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", html_attributes).model(),
            // @api.model
            Method::new("from_html", html_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:324): the sanitize branding of an html field.
    async fn html_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let record = record_arg(recs, &record_value).await?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // if options.get('inherit_branding'):
        if options.get("inherit_branding").is_some_and(Value::is_truthy) {
            // field = record._fields[field_name]
            let field = record.class().fields.get(&field_name).ok_or_else(|| {
                OdooError::internal(format!("KeyError: {field_name:?}"))
            })?;
            let (_sanitize, sanitize_overridable, _tags, sanitize_attributes, _style, sanitize_form, _cc, _output, _strip_style, _strip_classes) =
                html_sanitize_opts_of(field, &field_name, &record)?;
            if _sanitize {
                if sanitize_overridable {
                    // if record.env.user.has_group('base.group_sanitize_override'):
                    //     # Don't mark the field as 'sanitize' if the sanitize
                    //     # is defined as overridable and the user has the right
                    //     # to do so
                    //     return attrs
                    if has_sanitize_override_group(&record).await? {
                        return Ok(Ret::Value(Value::Object(attrs)));
                    }
                    // try:
                    //     field._check_sanitize_overridable(record)
                    // except UserError:
                    //     # The field contains element(s) that would be
                    //     # removed if sanitized. It means that someone who
                    //     # was part of a group allowing to bypass the
                    //     # sanitation saved that field previously. Mark the
                    //     # field as not editable.
                    //     attrs['data-oe-sanitize-prevent-edition'] = 1
                    //     return attrs
                    if let Err(error) = odoo_orm::fields_textual::html_check_sanitize_overridable(
                        field, &record, None,
                    )
                    .await
                    {
                        if error.is_user_error() {
                            attrs.insert(
                                "data-oe-sanitize-prevent-edition".to_string(),
                                Value::Int(1),
                            );
                            return Ok(Ret::Value(Value::Object(attrs)));
                        }
                        return Err(error);
                    }
                }
                // The field edition is not fully prevented and the sanitation cannot be bypassed
                // attrs['data-oe-sanitize'] = (
                //     'no_block' if field.sanitize_attributes
                //     else 1 if field.sanitize_form else 'allow_form')
                let flag = if sanitize_attributes {
                    v!("no_block")
                } else if sanitize_form {
                    Value::Int(1)
                } else {
                    v!("allow_form")
                };
                attrs.insert("data-oe-sanitize".to_string(), flag);
            }
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:352):
    /// the inner html of the element.
    async fn html_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        let (dom, root) = html_to_text::element_from_html(&element)?;
        let mut content: Vec<String> = Vec::new();
        // if element.text: content.append(element.text)
        if let Some(text) = dom.text(root) {
            if !text.is_empty() {
                content.push(text);
            }
        }
        // content.extend(html.tostring(child, encoding='unicode')
        //                for child in element.iterchildren(tag=etree.Element))
        for child in dom.structure_children(root) {
            content.push(dom_serialize(&dom, child, "html"));
        }
        // return '\n'.join(content)
        Ok(Ret::Value(Value::from(content.join("\n"))))
    }
}

/// `IrQwebFieldImage` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.image'`): Qweb Field Image.
///
/// Widget options:
///
/// ``class``
///     set as attribute on the generated `<img>` tag
pub struct IrQwebFieldImage;

impl ModelDef for IrQwebFieldImage {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.image".to_string()],
            ..ModelMeta::new("ir.qweb.field.image")
        }
        .description("Qweb Field Image")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("from_html", image_from_html).model(),
            Method::new("load_local_url", load_local_url),
            Method::new("load_remote_url", load_remote_url),
        ]
    }
}

/// `local_url_re` (ir_qweb_fields.py:372): `^/(?P<module>[^]]+)/static/(?P<rest>.+)$`.
static LOCAL_URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/(?<module>[^]]+)/static/(?<rest>.+)$").unwrap());
/// `redirect_url_re` (ir_qweb_fields.py:373) — Python `re.match` anchors at
/// the start of the string.
static REDIRECT_URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^/web/image/\d+-redirect/").unwrap());

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:376):
    /// the binary of the image the element shows.
    async fn image_from_html(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        let (dom, root) = html_to_text::element_from_html(&element)?;
        // if element.find('img') is None: return False
        let Some(img) = dom.find_element_child(root, "img") else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        // url = element.find('img').get('src')
        let url = dom.attr(img, "src").map(String::from).ok_or_else(|| {
            OdooError::internal("TypeError: the img element has no 'src' attribute")
        })?;

        let (path, query) = url_parse_path_and_query(&url);
        if path.starts_with("/web/image") {
            let fragments: Vec<&str> = path.split('/').collect();
            // url_id = fragments[3].split('-')[0]
            let fragment = fragment_of(&fragments, 3)?;
            let url_id = fragment.split('-').next().unwrap_or_default();
            // ir.attachment image urls: /web/image/<id>[-<checksum>][/...]
            // url of binary field on model: /web/image/<model>/<id>/<field>[/...]
            let (model, oid, field) = if is_digit(url_id) {
                ("ir.attachment".to_string(), url_id.to_string(), "raw".to_string())
            } else {
                (
                    query_get(&query, "model", fragment.to_string())?,
                    query_get(&query, "id", fragment_of(&fragments, 4)?.to_string())?,
                    query_get(&query, "field", fragment_of(&fragments, 5)?.to_string())?,
                )
            };
            // item = self.env[model].browse(int(oid))
            let item_recs = recs.env().try_model(&model)?;
            let oid = oid.trim().parse::<i64>().map_err(|_| {
                OdooError::internal(format!(
                    "ValueError: invalid literal for int() with base 10: {oid:?}"
                ))
            })?;
            let item = item_recs.browse(vec![Id::Db(oid)]);
            // if self.redirect_url_re.match(url_object.path):
            //     return self.load_remote_url(item.url)
            if REDIRECT_URL_RE.is_match(&path) {
                let item_url = item.get("url").await?;
                return load_remote_url(recs, &[item_url], &Object::new(), cx).await;
            }
            // return item[field]
            return Ok(Ret::Value(item.get(&field).await?));
        }

        // if self.local_url_re.match(url_object.path):
        //     return self.load_local_url(url)
        if LOCAL_URL_RE.is_match(&path) {
            return load_local_url(recs, &[Value::from(url)], &Object::new(), cx).await;
        }

        // return self.load_remote_url(url)
        load_remote_url(recs, &[Value::from(url)], &Object::new(), cx).await
    }
}

odoo_orm::method! {
    /// `load_local_url(self, url)` (ir_qweb_fields.py:406): read and validate
    /// a local image of an addon static directory.
    ///
    /// `file_open` is the odoo-tools port; the PIL validation
    /// (`I.open(f); image.load()`) goes through the `image` crate of
    /// odoo-tools. The Python `os.path.join` on the server keeps the `/`
    /// separators.
    async fn load_local_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let url: String = p.get("url", String::new())?;
        p.done()?;

        let (path, _query) = url_parse_path_and_query(&url);
        // match = self.local_url_re.match(urls.url_parse(url).path)
        let Some(captures) = LOCAL_URL_RE.captures(&path) else {
            return Err(OdooError::internal(
                "AttributeError: 'NoneType' object has no attribute 'group' (the url is not a local url)",
            ));
        };
        let rest = captures.name("rest").expect("the pattern names rest").as_str();
        let module = captures.name("module").expect("the pattern names module").as_str();
        // path = os.path.join(match.group('module'), 'static', rest)
        let file_path = format!("{module}/static/{rest}");

        let loaded = (|| -> OdooResult<Vec<u8>> {
            // with file_open(path, 'rb') as f: ...
            let mut file = odoo_tools::misc::file_open(&file_path, "rb", &[], &[])?;
            use std::io::Read;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            // force complete image load to ensure it's valid image data
            odoo_tools::image::binary_to_image(&bytes)?;
            // f.seek(0); return BinaryBytes(f.read())
            Ok(bytes)
        })();
        match loaded {
            Ok(bytes) => Ok(Ret::Value(Value::binary(bytes))),
            // except Exception: logger.exception("Failed to load local image %r", url)
            //                   return None
            Err(error) => {
                _logger().error(format!(
                    "Failed to load local image {}: {error}",
                    Value::from(url.as_str()).py_repr()
                ));
                Ok(Ret::Value(null))
            }
        }
    }
}

odoo_orm::method! {
    /// `load_remote_url(self, url)` (ir_qweb_fields.py:424): download and
    /// re-encode a remote image.
    ///
    /// The Python downloads with `requests.get(url, timeout=2.5)` — no HTTP
    /// client is in the crate's dependency list, so the download stays a
    /// `todo!` (the `data:` short-circuit below is ported).
    async fn load_remote_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let url: String = p.get("url", String::new())?;
        p.done()?;

        // if url.startswith('data:'):
        //     logger.debug("Cannot load binary data url %r", url)
        //     return None
        if url.starts_with("data:") {
            _logger().debug(format!(
                "Cannot load binary data url {}",
                Value::from(url.as_str()).py_repr()
            ));
            return Ok(Ret::Value(null));
        }

        // req = requests.get(url, timeout=REMOTE_CONNECTION_TIMEOUT)
        // # PIL needs a seekable file-like image so wrap result in IO buffer
        // image = I.open(io.BytesIO(req.content))
        // # force a complete load of the image data to validate it
        // image.load()
        // # don't use original data in case weird stuff was smuggled in, with
        // # luck PIL will remove some of it?
        // out = io.BytesIO()
        // image.save(out, image.format)
        // return BinaryBytes(out.getvalue())
        todo!(
            "TODO(port): ir_qweb_fields.py:436 uses requests.get (third-party HTTP client, \
             no crate in the dependency list)"
        )
    }
}

/// `IrQwebFieldMonetary` (`models.AbstractModel`, `_inherit =
/// 'ir.qweb.field.monetary'`, no `_name`).
pub struct IrQwebFieldMonetary;

impl ModelDef for IrQwebFieldMonetary {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.qweb.field.monetary"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("from_html", monetary_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:458).
    async fn monetary_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // lang = self.user_lang()
        let lang = lang_info(recs).await?;
        // value = element.find('span').text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let span = dom.find_element_child(root, "span").ok_or_else(|| {
            OdooError::internal(
                "AttributeError: 'NoneType' object has no attribute 'text_content'",
            )
        })?;
        let value = dom.text_content(span).trim().to_string();
        // return float(value.replace(lang.thousands_sep or '', '')
        //                   .replace(lang.decimal_point, '.'))
        let cleaned = value
            .replace(
                if lang.thousands_sep.is_empty() { "" } else { &lang.thousands_sep },
                "",
            )
            .replace(&lang.decimal_point, ".");
        let parsed = cleaned.trim().parse::<f64>().map_err(|_| {
            OdooError::internal(format!(
                "ValueError: could not convert string to float: {cleaned:?}"
            ))
        })?;
        Ok(Ret::Value(Value::from(parsed)))
    }
}

/// `IrQwebFieldDuration` (`models.AbstractModel`, `_name = _inherit =
/// 'ir.qweb.field.duration'`): Qweb Field Duration.
pub struct IrQwebFieldDuration;

impl ModelDef for IrQwebFieldDuration {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["ir.qweb.field.duration".to_string()],
            ..ModelMeta::new("ir.qweb.field.duration")
        }
        .description("Qweb Field Duration")
        .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("attributes", duration_attributes).model(),
            // @api.model
            Method::new("from_html", duration_from_html).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model attributes(self, record, field_name, options, values=None)`
    /// (ir_qweb_fields.py:473): the original value of the duration.
    async fn duration_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", null)?;
        let field_name: String = p.get("field_name", String::new())?;
        let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
        let values: Option<Value> = p.opt("values")?;
        p.done()?;
        let record = record_arg(recs, &record_value).await?;

        // attrs = super().attributes(record, field_name, options, values)
        let mut attrs = attrs_from_super(
            cx.call_super(
                recs,
                &[record_value.clone(), Value::from(field_name.as_str()), Value::Object(options.clone()), values.clone().unwrap_or(null)],
                &Object::new(),
            )
            .await,
        )?;
        // if options.get('inherit_branding'):
        //     attrs['data-oe-original'] = record[field_name]
        if options.get("inherit_branding").is_some_and(Value::is_truthy) {
            let original = record.get(&field_name).await?;
            attrs.insert("data-oe-original".to_string(), original);
        }
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `@api.model from_html(self, model, field, element)` (ir_qweb_fields.py:480):
    /// the non-localized value.
    async fn duration_from_html(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _model: String = p.get("model", String::new())?;
        let _field: Value = p.get("field", null)?;
        let element: String = p.get("element", String::new())?;
        p.done()?;

        // value = element.text_content().strip()
        let (dom, root) = html_to_text::element_from_html(&element)?;
        let value = dom.text_content(root).trim().to_string();
        // return float(value)
        let parsed = value.parse::<f64>().map_err(|_| {
            OdooError::internal(format!(
                "ValueError: could not convert string to float: {value:?}"
            ))
        })?;
        Ok(Ret::Value(Value::from(parsed)))
    }
}

//
// Local helpers of the converters.
//

/// `html_sanitize_opts(field)` with the Python attribute error: a field that
/// is not an html field has no `sanitize` attribute.
#[allow(clippy::type_complexity)]
fn html_sanitize_opts_of(
    field: &FieldDef,
    field_name: &str,
    record: &Records,
) -> OdooResult<(bool, bool, bool, bool, bool, bool, bool, String, bool, bool)> {
    if !matches!(field.args, FieldArgs::Html { .. }) {
        return Err(OdooError::internal(format!(
            "AttributeError: the field {field_name:?} of {} has no attribute 'sanitize'",
            record.model_name()
        )));
    }
    Ok(odoo_orm::fields_textual::html_sanitize_opts(field))
}

/// `record.env.user.has_group('base.group_sanitize_override')`, through the
/// method call (the group check needs the `base` addon at run time).
async fn has_sanitize_override_group(record: &Records) -> OdooResult<bool> {
    let result = record
        .env()
        .user()
        .call(
            "has_group",
            &[Value::Str("base.group_sanitize_override".to_string())],
            &Object::new(),
        )
        .await?;
    Ok(match result {
        Ret::Value(value) => value.is_truthy(),
        _ => false,
    })
}

/// Python `str.isdigit()` on the url id (ASCII digits — the ids are ASCII).
fn is_digit(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// `fragments[i]` with the Python `IndexError`.
fn fragment_of<'a>(fragments: &[&'a str], index: usize) -> OdooResult<&'a str> {
    fragments.get(index).copied().ok_or_else(|| {
        OdooError::internal("IndexError: list index out of range")
    })
}

/// `urls.url_parse(url)`: the path and the decoded query of a (possibly
/// relative) url — the parts `IrQwebFieldImage.from_html` reads. The fragment
/// (`#...`) is cut like werkzeug does; the query is form-decoded
/// (`unquote_plus`: `+` is a space, `%xx` decoded).
fn url_parse_path_and_query(url: &str) -> (String, Vec<(String, String)>) {
    // cut the fragment
    let without_fragment = url.split('#').next().unwrap_or(url);
    let (path, query) = match without_fragment.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (without_fragment, None),
    };
    let decoded_query: Vec<(String, String)> = query
        .unwrap_or_default()
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| match pair.split_once('=') {
            Some((key, value)) => (unquote_plus(key), unquote_plus(value)),
            None => (unquote_plus(pair), String::new()),
        })
        .collect();
    (path.to_string(), decoded_query)
}

/// `query.get(key, default)`: the first value of the key, else the default.
fn query_get(query: &[(String, String)], key: &str, default: String) -> OdooResult<String> {
    Ok(query
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.clone())
        .unwrap_or(default))
}

/// `urllib.parse.unquote_plus`: `+` is a space, `%xx` decoded (invalid escapes
/// stay as-is, like urllib).
fn unquote_plus(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte);
                    index += 3;
                } else {
                    out.push(b'%');
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The classes of this Python file, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IrQweb),
        Arc::new(IrQwebField),
        Arc::new(IrQwebFieldInteger),
        Arc::new(IrQwebFieldFloat),
        Arc::new(IrQwebFieldMany2one),
        Arc::new(IrQwebFieldContact),
        Arc::new(IrQwebFieldDate),
        Arc::new(IrQwebFieldDatetime),
        Arc::new(IrQwebFieldText),
        Arc::new(IrQwebFieldSelection),
        Arc::new(IrQwebFieldHtml),
        Arc::new(IrQwebFieldImage),
        Arc::new(IrQwebFieldMonetary),
        Arc::new(IrQwebFieldDuration),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// Push `method` at the end of the chain of its name (the base
    /// implementation position of the fixture).
    fn push_base(chains: &mut Vec<(String, Vec<Method>)>, method: Method) {
        match chains.iter_mut().find(|(name, _)| name == method.name) {
            Some((_, methods)) => methods.push(method),
            None => chains.push((method.name.to_string(), vec![method])),
        }
    }

    /// Push `method` at the head of the chain of its name (the most-derived
    /// position of the fixture).
    fn push_first(chains: &mut Vec<(String, Vec<Method>)>, method: Method) {
        match chains.iter_mut().find(|(name, _)| name == method.name) {
            Some((_, methods)) => methods.insert(0, method),
            None => chains.push((method.name.to_string(), vec![method])),
        }
    }

    /// The base chains of the fixture (the BaseModel methods).
    fn base_chains() -> Vec<(String, Vec<Method>)> {
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            push_base(&mut chains, method);
        }
        chains
    }

    odoo_orm::method! {
        /// The stub of the base `IrQwebField.attributes` (unit
        /// base-ir-qweb-render, ir_qweb_fields.py:120-141).
        async fn stub_attributes(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let mut p = Params::new(args, kwargs);
            let record_value: Value = p.get("record", null)?;
            let field_name: String = p.get("field_name", String::new())?;
            let options = options_arg(p.get::<Value>("options", Value::Object(Object::new()))?)?;
            let _values: Option<Value> = p.opt("values")?;
            p.done()?;
            let pair = record_value.as_slice().ok_or_else(|| {
                OdooError::internal("the record reference must be a [model_name, id] pair")
            })?;
            let model_name = pair.first().and_then(Value::as_str).unwrap_or_default();
            let id = pair.get(1).and_then(|id| Id::from_value(id).ok());
            let mut data = Object::new();
            // data['data-oe-model'] = record._name
            // data['data-oe-id'] = record.id
            // data['data-oe-field'] = field.name
            // data['data-oe-type'] = options.get('type')
            // data['data-oe-expression'] = options.get('expression')
            data.insert("data-oe-model".to_string(), Value::from(model_name));
            data.insert("data-oe-id".to_string(), id.map(|id| id.to_value()).unwrap_or(null));
            data.insert("data-oe-field".to_string(), Value::from(field_name.as_str()));
            data.insert("data-oe-type".to_string(), options.get("type").cloned().unwrap_or(null));
            data.insert(
                "data-oe-expression".to_string(),
                options.get("expression").cloned().unwrap_or(null),
            );
            Ok(Ret::Value(Value::Object(data)))
        }
    }

    odoo_orm::method! {
        /// The stub of `res.lang.get_installed` (unit base-res-currency): one
        /// installed language, `en_US`.
        async fn stub_get_installed(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let _ = recs;
            let p = Params::new(args, kwargs);
            p.done()?;
            Ok(Ret::Value(v!([v!(["en_US", "English (US)"])])))
        }
    }

    odoo_orm::method! {
        /// The stub of `res.lang._get_data(code=...)`: the fixture lang data
        /// (the `en_US` formats of a fresh database).
        async fn stub_get_data(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let _ = recs;
            let mut p = Params::new(args, kwargs);
            let code: String = p.get("code", String::new())?;
            p.done()?;
            let mut data = Object::new();
            data.insert("id".to_string(), Value::Int(1));
            data.insert("code".to_string(), Value::from(code.as_str()));
            data.insert("date_format".to_string(), v!("%m/%d/%Y"));
            data.insert("time_format".to_string(), v!("%H:%M:%S"));
            data.insert("decimal_point".to_string(), v!("."));
            data.insert("thousands_sep".to_string(), v!(","));
            data.insert("grouping".to_string(), v!(""));
            Ok(Ret::Value(Value::Object(data)))
        }
    }

    odoo_orm::method! {
        /// The stub of `ir.model.fields.get_field_selection` (unit
        /// base-ir-model-fields): no translation of the selection labels.
        async fn stub_get_field_selection(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let _ = recs;
            let mut p = Params::new(args, kwargs);
            let _model: String = p.get("model", String::new())?;
            let _field: String = p.get("field", String::new())?;
            p.done()?;
            Ok(Ret::Value(Value::Object(Object::new())))
        }
    }

    /// A fixture registry with the converter models (each one with the stub of
    /// the base `attributes` as its base implementation), the `res.lang` /
    /// `res.users` / `ir.model.fields` stand-ins the converters read, and the
    /// `test.model` the records live on, on a null cursor.
    async fn converter_env(record_seed: Object) -> (Records, Records) {
        let mut registry = Registry::init("test_db_he_qweb", Vec::new());

        let mut base = ModelClass::new("ir.qweb.field", ModelMeta::new("ir.qweb.field"));
        base.meta.abstract_ = true;
        let mut chains = base_chains();
        push_base(&mut chains, Method::new("attributes", stub_attributes).model());
        for method in IrQwebField.methods() {
            push_first(&mut chains, method);
        }
        for (name, methods) in chains {
            base.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.qweb.field", Arc::new(base));

        // the other converter models, each with the base `attributes` stub
        for (name, methods) in [
            ("ir.qweb.field.integer", IrQwebFieldInteger.methods()),
            ("ir.qweb.field.float", IrQwebFieldFloat.methods()),
            ("ir.qweb.field.many2one", IrQwebFieldMany2one.methods()),
            ("ir.qweb.field.contact", IrQwebFieldContact.methods()),
            ("ir.qweb.field.date", IrQwebFieldDate.methods()),
            ("ir.qweb.field.datetime", IrQwebFieldDatetime.methods()),
            ("ir.qweb.field.text", IrQwebFieldText.methods()),
            ("ir.qweb.field.selection", IrQwebFieldSelection.methods()),
            ("ir.qweb.field.html", IrQwebFieldHtml.methods()),
            ("ir.qweb.field.image", IrQwebFieldImage.methods()),
            ("ir.qweb.field.monetary", IrQwebFieldMonetary.methods()),
            ("ir.qweb.field.duration", IrQwebFieldDuration.methods()),
        ] {
            let mut class = ModelClass::new(name, ModelMeta::new(name));
            class.meta.abstract_ = true;
            let mut chains = base_chains();
            push_base(&mut chains, Method::new("attributes", stub_attributes).model());
            for method in methods {
                push_first(&mut chains, method);
            }
            for (name, methods) in chains {
                class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
            }
            registry.set_model(name, Arc::new(class));
        }

        // the ir.qweb model (the directive hooks)
        let mut qweb = ModelClass::new("ir.qweb", ModelMeta::new("ir.qweb"));
        qweb.meta.abstract_ = true;
        let mut qweb_chains = base_chains();
        push_base(
            &mut qweb_chains,
            Method::new("_directives_eval_order", stub_directives),
        );
        for method in IrQweb.methods() {
            push_first(&mut qweb_chains, method);
        }
        for (name, methods) in qweb_chains {
            qweb.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.qweb", Arc::new(qweb));

        // res.lang: the installed languages the get_lang inlining reads
        let mut lang = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        lang.meta.abstract_ = true;
        let mut lang_chains = base_chains();
        push_first(&mut lang_chains, Method::new("get_installed", stub_get_installed).model());
        push_first(&mut lang_chains, Method::new("_get_data", stub_get_data).model());
        push_first(&mut lang_chains, Method::new("_lang_get", stub_lang_get).model());
        for (name, methods) in lang_chains {
            lang.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.lang", Arc::new(lang));

        // res.users: the user record env.user() browses (the SUPERUSER_ID of
        // the null-cursor environment)
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.meta.log_access = false;
        for mut field in [
            odoo_orm::fields::FieldDef::id(),
            odoo_orm::fields::FieldDef::char("lang"),
            odoo_orm::fields::FieldDef::char("tz"),
            odoo_orm::fields::FieldDef::char("name"),
        ] {
            let field_name = field.name.clone();
            field.setup_attrs("res.users", &field_name);
            users.fields.insert(field.name.clone(), field);
        }
        registry.set_model("res.users", Arc::new(users));

        // ir.model.fields: the selection-label translations (none)
        let mut ir_fields = ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields"));
        ir_fields.meta.abstract_ = true;
        let mut ir_chains = base_chains();
        push_first(&mut ir_chains, Method::new("get_field_selection", stub_get_field_selection).model());
        for (name, methods) in ir_chains {
            ir_fields.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.model.fields", Arc::new(ir_fields));

        // the model the fixture record lives on
        let mut model = ModelClass::new("test.model", ModelMeta::new("test.model"));
        model.meta.log_access = false;
        for mut field in [
            odoo_orm::fields::FieldDef::id(),
            odoo_orm::fields::FieldDef::char("name"),
            odoo_orm::fields::FieldDef::html("body"),
            odoo_orm::fields::FieldDef::selection(
                "state",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("a".to_string(), "Alpha".to_string()),
                    ("b".to_string(), "Beta".to_string()),
                ]),
            ),
            odoo_orm::fields::FieldDef::many2one("partner_id", "test.model"),
        ] {
            let field_name = field.name.clone();
            field.setup_attrs("test.model", &field_name);
            model.fields.insert(field.name.clone(), field);
        }
        registry.set_model("test.model", Arc::new(model));

        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        // seed the fixture user (the env.user() reads of user_lang_info)
        env.model("res.users")
            .browse(Id::Db(1))
            .update_cache(
                vals! {"lang": "en_US", "tz": null, "name": "Mitchell Admin"},
                false,
            )
            .await
            .unwrap();
        let record = env.model("test.model").browse(Id::Db(7));
        // the defaults of the fields the converters read, under the seed
        let mut values = vals! {
            "name": "",
            "body": null,
            "state": null,
            "partner_id": null,
        };
        for (name, value) in &record_seed {
            values.insert(name.clone(), value.clone());
        }
        record.update_cache(values, false).await.unwrap();
        (env.model("ir.qweb.field"), record)
    }

    /// The record reference the engine passes (`[model_name, id]`).
    fn record_ref() -> Value {
        v!(["test.model", 7])
    }

    /// The `Value` of a `Ret`, for the tests.
    fn ret_value(ret: Ret) -> Value {
        match ret {
            Ret::Value(value) => value,
            Ret::None => null,
            Ret::Records(records) => Value::from(records.int_ids().unwrap()),
        }
    }

    /// The base `attributes` stub is reachable through the chain and the
    /// `attributes` extension adds the placeholder / translation state.
    #[tokio::test]
    async fn test_field_attributes() {
        let (converter, _record) = converter_env(vals! {"name": "hello"}).await;
        let ret = converter
            .call(
                "attributes",
                &[
                    record_ref(),
                    v!("name"),
                    v!({"translate": true, "placeholder": "Type here"}),
                    null,
                ],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(attrs) = ret else { panic!("expected a value") };
        assert_eq!(attrs.get("data-oe-model").and_then(Value::as_str), Some("test.model"));
        assert_eq!(attrs.get("data-oe-field").and_then(Value::as_str), Some("name"));
        assert_eq!(attrs.get("placeholder").and_then(Value::as_str), Some("Type here"));
        // the context has no lang: env.lang is en_US, the base lang —
        // 'translated' (ir_qweb_fields.py:77-79)
        assert_eq!(
            attrs.get("data-oe-translation-state").and_then(Value::as_str),
            Some("translated")
        );
    }

    /// A value that differs from its base-lang value is `to_translate`
    /// (ir_qweb_fields.py:80-83) — the context lang differs from the base
    /// lang and the stored translations of the char field are empty.
    #[tokio::test]
    async fn test_field_attributes_to_translate() {
        let (converter, _record) = converter_env(vals! {"name": "hello"}).await;
        let converter = converter.with_context(vals!({"lang": "fr_FR"}));
        // res.lang._lang_get of the fixture: any code is installed
        let ret = converter
            .call(
                "attributes",
                &[record_ref(), v!("name"), v!({"translate": true}), null],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(attrs) = ret else { panic!("expected a value") };
        assert_eq!(
            attrs.get("data-oe-translation-state").and_then(Value::as_str),
            Some("to_translate")
        );
    }

    /// `options['translate']` missing is the Python `KeyError`
    /// (ir_qweb_fields.py:74).
    #[tokio::test]
    async fn test_field_attributes_missing_translate_key() {
        let (converter, _record) = converter_env(vals! {"name": "hello"}).await;
        let error = converter
            .call("attributes", &[record_ref(), v!("name"), v!({}), null], &Object::new())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("KeyError: 'translate'"), "{error}");
    }

    /// `from_html` (the base converter): the text content of the element,
    /// False when empty (ir_qweb_fields.py:99-100).
    #[tokio::test]
    async fn test_field_from_html() {
        let (converter, _record) = converter_env(Object::new()).await;
        let ret = converter
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<span> hello </span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_str(), Some("hello"));
        let ret = converter
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<span>  </span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret), Value::Bool(false));
    }

    /// `value_from_string` passes the value through (ir_qweb_fields.py:95-96).
    #[tokio::test]
    async fn test_value_from_string() {
        let (converter, _record) = converter_env(Object::new()).await;
        let ret = converter
            .call("value_from_string", &[v!("abc")], &Object::new())
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_str(), Some("abc"));
    }

    /// `IrQwebFieldInteger.from_html` strips the thousands separator
    /// (ir_qweb_fields.py:109-112).
    #[tokio::test]
    async fn test_integer_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let integer = env.model("ir.qweb.field.integer");
        let ret = integer
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<span>42,000</span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        // en_US thousands_sep is ','
        assert_eq!(ret_value(ret).as_i64(), Some(42000));
    }

    /// `IrQwebFieldFloat.from_html` strips the thousands separator and maps
    /// the decimal point (ir_qweb_fields.py:121-125).
    #[tokio::test]
    async fn test_float_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let float = env.model("ir.qweb.field.float");
        let ret = float
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<span>1,234.5</span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_f64(), Some(1234.5));
    }

    /// `IrQwebFieldText.from_html` is `html_to_text(element)`
    /// (ir_qweb_fields.py:297-298).
    #[tokio::test]
    async fn test_text_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let text = env.model("ir.qweb.field.text");
        let ret = text
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<div>foo<br/>bar</div>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_str(), Some("foo\nbar"));
    }

    /// `IrQwebFieldSelection.from_html` maps the label back to the value
    /// (ir_qweb_fields.py:307-315).
    #[tokio::test]
    async fn test_selection_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let selection = env.model("ir.qweb.field.selection");
        let ret = selection
            .call(
                "from_html",
                &[v!("test.model"), v!("state"), v!("<span>Beta</span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_str(), Some("b"));
        // an unknown label is the Python ValueError
        let error = selection
            .call(
                "from_html",
                &[v!("test.model"), v!("state"), v!("<span>Gamma</span>")],
                &Object::new(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("No value found for label"), "{error}");
    }

    /// `IrQwebFieldHtml.from_html` is the inner html of the element
    /// (ir_qweb_fields.py:352-358).
    #[tokio::test]
    async fn test_html_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let html = env.model("ir.qweb.field.html");
        let ret = html
            .call(
                "from_html",
                &[
                    v!("test.model"),
                    v!("body"),
                    v!("<span>text <b>bold</b><i>it</i></span>"),
                ],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_str(), Some("text \n<b>bold</b>\n<i>it</i>"));
    }

    /// `IrQwebFieldHtml.attributes`: a sanitize html field is marked
    /// `no_block` (the defaults of the sanitize parameters).
    #[tokio::test]
    async fn test_html_attributes_sanitize() {
        let (env, _record) = converter_env(vals! {"body": "<p>x</p>"}).await;
        let html = env.model("ir.qweb.field.html");
        let ret = html
            .call(
                "attributes",
                &[record_ref(), v!("body"), v!({"inherit_branding": true}), null],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(attrs) = ret else { panic!("expected a value") };
        // sanitize=True, sanitize_attributes=True (defaults): 'no_block'
        assert_eq!(attrs.get("data-oe-sanitize").and_then(Value::as_str), Some("no_block"));
        assert_eq!(attrs.get("data-oe-model").and_then(Value::as_str), Some("test.model"));
    }

    /// `IrQwebFieldDuration.attributes` adds the original value under
    /// branding (ir_qweb_fields.py:473-477).
    #[tokio::test]
    async fn test_duration_attributes() {
        let (env, _record) = converter_env(vals! {"name": "3.5"}).await;
        let duration = env.model("ir.qweb.field.duration");
        let ret = duration
            .call(
                "attributes",
                &[record_ref(), v!("name"), v!({"inherit_branding": true}), null],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(attrs) = ret else { panic!("expected a value") };
        assert_eq!(attrs.get("data-oe-original").and_then(Value::as_str), Some("3.5"));
    }

    /// `IrQwebFieldDuration.from_html` parses the raw float
    /// (ir_qweb_fields.py:480-484).
    #[tokio::test]
    async fn test_duration_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let duration = env.model("ir.qweb.field.duration");
        let ret = duration
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<span>2.5</span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_f64(), Some(2.5));
    }

    /// `IrQwebFieldMonetary.from_html` reads the span inside the element
    /// (ir_qweb_fields.py:458-464); a missing span is the Python
    /// AttributeError.
    #[tokio::test]
    async fn test_monetary_from_html() {
        let (env, _record) = converter_env(Object::new()).await;
        let monetary = env.model("ir.qweb.field.monetary");
        let ret = monetary
            .call(
                "from_html",
                &[
                    v!("test.model"),
                    v!("name"),
                    v!("<span><span>1,234.5</span></span>"),
                ],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_f64(), Some(1234.5));

        let error = monetary
            .call(
                "from_html",
                &[v!("test.model"), v!("name"), v!("<div>x</div>")],
                &Object::new(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("'NoneType' object"), "{error}");
    }

    /// `IrQwebFieldImage.from_html` on a binary-field url:
    /// `/web/image/<model>/<id>/<field>` reads the field of the record
    /// (ir_qweb_fields.py:391-399).
    #[tokio::test]
    async fn test_image_from_html_binary_field_url() {
        let (env, _record) = converter_env(vals! {"name": "hello"}).await;
        let image = env.model("ir.qweb.field.image");
        let ret = image
            .call(
                "from_html",
                &[
                    v!("test.model"),
                    v!("body"),
                    v!("<span><img src=\"/web/image/test.model/7/name\"/></span>"),
                ],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret).as_str(), Some("hello"));
    }

    /// `IrQwebFieldImage.from_html` without an img element is False
    /// (ir_qweb_fields.py:377-379).
    #[tokio::test]
    async fn test_image_from_html_no_img() {
        let (env, _record) = converter_env(vals! {"name": "hello"}).await;
        let image = env.model("ir.qweb.field.image");
        let ret = image
            .call(
                "from_html",
                &[v!("test.model"), v!("body"), v!("<span>no image</span>")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert_eq!(ret_value(ret), Value::Bool(false));
    }

    /// `load_local_url` on a missing file: the error is logged and None
    /// returned (ir_qweb_fields.py:413-422).
    #[tokio::test]
    async fn test_load_local_url_missing_file() {
        let (env, _record) = converter_env(Object::new()).await;
        let image = env.model("ir.qweb.field.image");
        let ret = image
            .call(
                "load_local_url",
                &[v!("/no_such_addon/static/nope.png")],
                &Object::new(),
            )
            .await
            .unwrap();
        assert!(ret_value(ret).is_null());
    }

    /// `load_remote_url` short-circuits on data urls
    /// (ir_qweb_fields.py:425-427).
    #[tokio::test]
    async fn test_load_remote_url_data() {
        let (env, _record) = converter_env(Object::new()).await;
        let image = env.model("ir.qweb.field.image");
        let ret = image
            .call("load_remote_url", &[v!("data:image/png;base64,AAA")], &Object::new())
            .await
            .unwrap();
        assert!(ret_value(ret).is_null());
    }

    /// `_directives_eval_order` inserts `placeholder` one slot before `att`
    /// (`directives.index('att') - 1`, ir_qweb_fields.py:50-51) — the stub
    /// feeds the super's list.
    #[tokio::test]
    async fn test_directives_eval_order() {
        let (env, _record) = converter_env(Object::new()).await;
        let qweb = env.model("ir.qweb");
        let ret = qweb.call("_directives_eval_order", &[], &Object::new()).await.unwrap();
        assert_eq!(
            ret_value(ret)
                .as_slice()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>(),
            vec!["esc", "placeholder", "out", "att", "widget"]
        );
    }

    /// `IrQweb._compile_directive_placeholder` is the engine seam (todo).
    #[tokio::test]
    #[should_panic(expected = "TODO(port): ir_qweb_fields.py:40")]
    async fn test_compile_directive_placeholder_is_todo() {
        let (env, _record) = converter_env(Object::new()).await;
        let qweb = env.model("ir.qweb");
        let _ = qweb
            .call("_compile_directive_placeholder", &[v!("<span/>"), v!({}), null], &Object::new())
            .await;
    }

    /// `IrQwebFieldContact.get_record_to_html` is the record-protocol seam.
    #[tokio::test]
    #[should_panic(expected = "TODO(port): ir_qweb_fields.py:189")]
    async fn test_get_record_to_html_is_todo() {
        let (env, _record) = converter_env(Object::new()).await;
        let contact = env.model("ir.qweb.field.contact");
        let _ = contact.call("get_record_to_html", &[v!([1])], &Object::new()).await;
    }

    /// `load_remote_url` downloads through `requests` — the dependency seam.
    #[tokio::test]
    #[should_panic(expected = "TODO(port): ir_qweb_fields.py:436")]
    async fn test_load_remote_url_is_todo() {
        let (env, _record) = converter_env(Object::new()).await;
        let image = env.model("ir.qweb.field.image");
        let _ = image
            .call("load_remote_url", &[v!("http://example.com/a.png")], &Object::new())
            .await;
    }

    odoo_orm::method! {
        /// The stub of the base `ir.qweb._directives_eval_order` (unit
        /// base-ir-qweb): the directives up to `att`.
        async fn stub_directives(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let _ = recs;
            let p = Params::new(args, kwargs);
            p.done()?;
            Ok(Ret::Value(v!(["esc", "out", "att", "widget"])))
        }
    }

    odoo_orm::method! {
        /// The stub of `res.lang._lang_get` (unit base-res-currency): any
        /// code the fixture is asked about is installed.
        async fn stub_lang_get(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let _ = recs;
            let mut p = Params::new(args, kwargs);
            let _code: String = p.get("code", String::new())?;
            p.done()?;
            Ok(Ret::Value(Value::Bool(true)))
        }
    }

    /// `url_parse_path_and_query` splits the path and form-decodes the query.
    #[test]
    fn test_url_parse_path_and_query() {
        let (path, query) =
            url_parse_path_and_query("/web/image/res.partner/42/image?model=x&id=7&field=y");
        assert_eq!(path, "/web/image/res.partner/42/image");
        assert_eq!(query_get(&query, "model", "d".into()).unwrap(), "x");
        assert_eq!(query_get(&query, "id", "d".into()).unwrap(), "7");
        assert_eq!(query_get(&query, "missing", "default".into()).unwrap(), "default");

        // a fragment is cut, plus signs are spaces, escapes decoded
        let (path, query) = url_parse_path_and_query("/x?a=my+model");
        assert_eq!(path, "/x");
        assert_eq!(query_get(&query, "a", "d".into()).unwrap(), "my model");
        let (_path, query) = url_parse_path_and_query("/web/image/1-x/a#frag");
        assert!(query.is_empty());
    }

    /// `unquote_plus` keeps invalid escapes as-is (urllib semantics).
    #[test]
    fn test_unquote_plus() {
        assert_eq!(unquote_plus("a+b"), "a b");
        assert_eq!(unquote_plus("%2Fpath"), "/path");
        assert_eq!(unquote_plus("%zz"), "%zz");
        assert_eq!(unquote_plus("h%C3%A9llo"), "h\u{e9}llo");
    }

    /// `is_digit` is the ASCII `str.isdigit()`.
    #[test]
    fn test_is_digit() {
        assert!(is_digit("42"));
        assert!(!is_digit(""));
        assert!(!is_digit("4x"));
        assert!(!is_digit("-4"));
    }

    /// `LOCAL_URL_RE` / `REDIRECT_URL_RE` shapes (ir_qweb_fields.py:372-373).
    #[test]
    fn test_url_regexes() {
        let captures = LOCAL_URL_RE.captures("/html_editor/static/lib/x.png").unwrap();
        assert_eq!(captures.name("module").unwrap().as_str(), "html_editor");
        assert_eq!(captures.name("rest").unwrap().as_str(), "lib/x.png");
        assert!(LOCAL_URL_RE.captures("/web/image/1/2").is_none());
        assert!(REDIRECT_URL_RE.is_match("/web/image/12-redirect/name"));
        assert!(!REDIRECT_URL_RE.is_match("/web/image/12/name"));
    }
}
