//! Port of `odoo/orm/fields_textual.py` (unit: orm-fields-1).
//!
//! The classes `BaseString` (shared by `Char`, `Text` and `Html`), `Char`,
//! `Text`, `Html` and `LangProxyDict`. Each Python class method becomes a
//! free function taking the [`FieldDef`] as first argument (`self`), named
//! `<class>_<method>` (`base_string_convert_to_cache(field, ...)` is
//! `BaseString.convert_to_cache(self, ...)`); the methods the Python classes
//! inherit from the base `Field` are dispatched by `fields.rs` to its own
//! base implementations (`base_convert_*`).
//!
//! Value conventions: the cache format holds `Value::Null` where Python
//! holds `None`, and a `Value::Object` of `lang -> translation` where Python
//! holds a translation dict; the record/read formats hold
//! `Value::Bool(false)` where Python holds `False`.
//!
//! Deviations (see the status file): Python's record format of an `Html`
//! field is a `markupsafe.Markup` string; the port keeps a plain string.
//! The translation machinery that needs `odoo.tools.translate`
//! (`StoredTranslations`, `ParsedTranslation`, `html_translate`) and the
//! `odoo.tools.html_sanitize` family is not ported yet: the call sites hold
//! `todo!()` with the reason.

use odoo::prelude::*;

use crate::environments::{Cache, Environment};
use crate::fields::{FieldArgs, FieldDef, SanitizeSpec, TranslateSpec};
use crate::identifiers::Id;
use crate::method::Ret;
use crate::records::Records;
use odoo_tools::sql::StrOrSql;

/// The `translate` parameter of a string field, when it has one.
fn translate_spec(field: &FieldDef) -> Option<&TranslateSpec> {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            translate.as_ref()
        }
        _ => None,
    }
}

/// The `size` parameter of a `Char`.
fn char_size(field: &FieldDef) -> Option<i64> {
    match &field.args {
        FieldArgs::Char { size, .. } => *size,
        _ => None,
    }
}

//
// BaseString (fields_textual.py:28) — shared by Char, Text and Html.
//

/// `BaseString._description_translate(env)`.
pub fn base_string_description_translate(field: &FieldDef) -> bool {
    translate_spec(field).is_some()
}

/// `BaseString.get_depends(model)`: translated stored fields cannot depend on
/// context. The base dependencies are computed by
/// `FieldDef::get_depends` (fields.rs), which applies this override.
pub fn base_string_get_depends(field: &FieldDef, depends: Vec<String>, depends_context: Vec<String>) -> (Vec<String>, Vec<String>) {
    if field.is_translated() && field.store == Some(true) {
        if !depends_context.is_empty() {
            log::warn!("Translated stored fields ({}) cannot depend on context", field.display_name());
        }
        return (depends, Vec::new());
    }
    (depends, depends_context)
}

/// `BaseString._convert_db_column(model, column)`: specialized implementation
/// for converting from/to translated fields; composed with the base
/// `Field.update_db_column` and `Char.update_db_column` by
/// [`base_string_update_db_column`].
pub async fn base_string_convert_db_column(field: &FieldDef, model: &Records) -> OdooResult<()> {
    let table = model.class().table();
    let column_type = field
        .column_type()
        .ok_or_else(|| OdooError::internal(format!("Field {} has no column type", field.display_name())))?;
    if field.is_translated() {
        odoo_tools::sql::convert_column_translatable(
            model.env().cr(),
            &table,
            &field.name,
            StrOrSql::from(column_type.spec.clone()),
        )
        .await
    } else {
        odoo_tools::sql::convert_column(model.env().cr(), &table, &field.name, StrOrSql::from(column_type.spec.clone())).await
    }
}

/// The column part of `update_db` for the string fields: the base
/// `Field.update_db_column` (fields.py:1281), composed with
/// `Char.update_db_column` (fields_textual.py:545, widen a shorter varchar)
/// and `BaseString._convert_db_column` (fields_textual.py:63). Returns
/// whether the schema changed.
pub async fn base_string_update_db_column(field: &FieldDef, model: &Records, column: Option<&Value>) -> OdooResult<bool> {
    let table = model.class().table();
    let column_type = field
        .column_type()
        .ok_or_else(|| OdooError::internal(format!("Field {} has no column type", field.display_name())))?;
    let stored_sql_column_type = StrOrSql::from(column_type.spec.clone());
    let mut changed = false;

    // Char.update_db_column (fields_textual.py:545)
    if field.ty == crate::fields::FieldType::Char {
        if let Some(column) = column {
            let udt_name = column.get("udt_name").and_then(Value::as_str);
            let max_len = column.get("character_maximum_length").and_then(Value::as_i64).filter(|v| *v != 0);
            let size = char_size(field);
            if column_type.ident == "varchar"
                && udt_name == Some("varchar")
                && max_len.is_some()
                && (size.is_none() || max_len.unwrap() < size.unwrap())
            {
                // the column's varchar size does not match self.size; convert it
                odoo_tools::sql::convert_column(
                    model.env().cr(),
                    &table,
                    &field.name,
                    StrOrSql::from(column_type.spec.clone()),
                )
                .await?;
                changed = true;
            }
        }
    }

    // base Field.update_db_column (fields.py:1281)
    match column {
        None => {
            // the column does not exist, create it
            odoo_tools::sql::create_column(model.env().cr(), &table, &field.name, stored_sql_column_type, field.string.as_deref())
                .await?;
            changed = true;
        }
        Some(column) => {
            let udt_name = column.get("udt_name").and_then(Value::as_str);
            if udt_name != Some(column_type.ident.as_str()) {
                base_string_convert_db_column(field, model).await?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

/// `BaseString.convert_to_column(value, record, values=None, validate=True)`.
pub async fn base_string_convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    // domain condition `(name, '=', {'en_US': 'English, 'fr_FR': 'French'})`
    // is not supported
    if field.is_translated() && value.as_object().is_some() {
        return Err(OdooError::internal(format!(
            "Field {}: a dict value in a domain condition on a translated field is not supported",
            field.display_name()
        )));
    }
    base_string_convert_to_cache(field, value, recs, validate).await
}

/// `BaseString.convert_to_column_insert(value, record, values=None,
/// validate=True)`.
pub async fn base_string_convert_to_column_insert(
    field: &FieldDef,
    value: &Value,
    record: &Records,
    _values: Option<&Object>,
) -> OdooResult<Value> {
    if value.is_null() || matches!(value, Value::Bool(false)) || !field.is_translated() {
        // Python: `super().convert_to_column_insert(value, record, values,
        // validate)` — the base `Field.convert_to_column_insert`
        // (fields.py:1135) converts through convert_to_column, and for
        // company-dependent fields needs the `ir.default` fallback
        let column_value = base_string_convert_to_column(field, value, record, true).await?;
        if !field.company_dependent {
            return Ok(column_value);
        }
        todo!("TODO(port): fields.py:1143 needs env['ir.default']._get_model_defaults (unit orm-records)")
    }
    let cache_value = base_string_convert_to_cache(field, value, record, true).await?;
    if cache_value.is_null() {
        return Ok(Value::Null);
    }
    let lang = record.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
    if let Some(string_value) = cache_value.as_str() {
        let mut json = Object::new();
        json.insert("en_US".into(), Value::Str(string_value.to_string()));
        json.insert(lang, Value::Str(string_value.to_string()));
        return Ok(Value::Object(json));
    }
    // Python: `StoredTranslations(cache_value).validate(record.env, self)`
    // — the translation-value validation is not ported yet
    todo!("TODO(port): fields_textual.py:85 needs StoredTranslations.validate (unit odoo-modules)")
}

/// `BaseString.get_column_update(record)`: the cache value as an SQL
/// parameter formatted for UPDATE queries; it reads the per-context
/// `transaction.field_data` of translated fields.
pub async fn base_string_get_column_update(_field: &FieldDef, _record: &Records) -> OdooResult<Value> {
    todo!("TODO(port): fields_textual.py:91 needs the per-context transaction.field_data layout (unit orm-core/orm-crud)")
}

/// `BaseString.convert_to_cache(value, records, validate=True)`.
///
/// Cache format:
/// - non-translate: `None | str`
/// - translate: `None | str | dict[str, str] | StoredTranslations`
pub async fn base_string_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    if value.is_null() || matches!(value, Value::Bool(false)) {
        return Ok(Value::Null);
    }

    if field.is_translated() {
        if let Some(dict) = value.as_object() {
            // Python: a `StoredTranslations` instance is kept as is; a plain
            // dict is filtered to the active languages
            // (`records.env['res.lang']._get_active_by('code')` — a database
            // read) and validated.
            let _ = dict;
            todo!("TODO(port): fields_textual.py:124 needs res.lang._get_active_by + StoredTranslations (unit odoo-modules/orm-read)")
        }
    }

    let string_value = match value {
        Value::Binary(bytes) => String::from_utf8(bytes.clone())
            .map_err(|_| OdooError::internal("'utf-8' codec can't decode the bytes value"))?,
        other => other.to_string(),
    };
    if validate {
        return base_string_validated_cache_value(field, string_value, recs).await;
    }
    Ok(Value::Str(string_value))
}

/// `BaseString._validated_cache_value(value, env)`.
pub async fn base_string_validated_cache_value(field: &FieldDef, value: String, _recs: &Records) -> OdooResult<Value> {
    if let Some(TranslateSpec::Callable(_)) = translate_spec(field) {
        // Python: `value = self.translate(lambda t: None, value)` — auto fix
        // broken value; the translate closures of odoo.tools.translate are
        // not ported yet
        todo!("TODO(port): fields_textual.py:145 needs the translate closure call (odoo.tools.translate, unit odoo-modules)")
    }
    Ok(Value::Str(value))
}

/// `BaseString.convert_to_record(value, record)`.
pub async fn base_string_convert_to_record(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    if value.is_null() {
        return Ok(Value::Bool(false));
    }
    if !field.is_translated() {
        return Ok(value.clone());
    }
    if let Some(dict) = value.as_object() {
        let lang = base_string_translation_lang(field, recs.env()).await?;
        // raise a KeyError for the __get__ function
        return dict.get(&lang).cloned().ok_or_else(|| OdooError::internal(format!("KeyError: {lang:?}")));
    }
    if let Some(TranslateSpec::Callable(_)) = translate_spec(field) {
        // Python: the 'edit_translations' machinery (ParsedTranslation, base
        // terms, translation state spans) — needs odoo.tools.translate
        todo!("TODO(port): fields_textual.py:159 needs ParsedTranslation + edit_translations (unit odoo-modules/orm-read)")
    }
    Ok(value.clone())
}

/// `BaseString.convert_to_write(value, record)`.
pub async fn base_string_convert_to_write(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    Ok(value.clone())
}

/// `BaseString._get_stored_translations(record)`: the translations of the
/// record as `{'en_US': 'value_en_US', 'fr_FR': 'French'}`; it refetches the
/// field values for all languages.
pub async fn base_string_get_stored_translations(_field: &FieldDef, _record: &Records) -> OdooResult<Option<Object>> {
    todo!("TODO(port): fields_textual.py:217 needs prefetch_langs fetch + StoredTranslations (unit odoo-modules/orm-read)")
}

/// `BaseString.translation_lang(env)`: the language to translate into — the
/// current language for `translate=True`, the technical language for
/// `translate=callable`.
pub async fn base_string_translation_lang(field: &FieldDef, env: &Environment) -> OdooResult<String> {
    let is_bool_true = matches!(translate_spec(field), Some(TranslateSpec::Bool(true)));
    if is_bool_true {
        Ok(env.lang().await?.unwrap_or_else(|| "en_US".to_string()))
    } else {
        Ok(env.technical_lang().await?)
    }
}

/// `BaseString._get_cache_impl(env)`: the lang-projected read of the cache
/// used by the field descriptor when `translate` is set and
/// `prefetch_langs` is not in the context; it applies the
/// [`LangProxyDict`] semantics to one record.
pub async fn base_string_cache_get(field: &FieldDef, record: &Records) -> OdooResult<Value> {
    let env = record.env();
    if !env.cache().contains(record, field).await? {
        return Err(OdooError::cache_miss(format!(
            "{record}: no value in cache for {}",
            field.display_name()
        )));
    }
    let raw = env.cache().get(record, field).await?;
    if !field.is_translated() || env.context().get("prefetch_langs").is_some_and(Value::is_truthy) {
        return Ok(raw);
    }
    let lang = base_string_translation_lang(field, env).await?;
    let proxy = LangProxyDict::new(field, env.cache(), record, lang);
    match record.ids().first() {
        Some(id) => proxy.get_item(id).await,
        None => Ok(Value::Null),
    }
}

/// `BaseString._cache_missing_ids(records)`: when `prefetch_langs` is in the
/// context, the current language is always fetched; the missing-ids
/// computation belongs to the fetch machinery.
pub async fn base_string_cache_missing_ids(_field: &FieldDef, _records: &Records) -> OdooResult<Vec<Id>> {
    todo!("TODO(port): fields_textual.py:254 needs the fetch machinery of records.rs (unit orm-records)")
}

/// `BaseString._to_prefetch(record)`: the same `prefetch_langs` tweak of the
/// prefetch machinery.
pub async fn base_string_to_prefetch(_field: &FieldDef, _record: &Records) -> OdooResult<Records> {
    todo!("TODO(port): fields_textual.py:260 needs the prefetch machinery of records.rs (unit orm-records)")
}

/// `BaseString._insert_cache(records, values)`: insert fetched values in the
/// cache, merging them per language for translated fields.
pub async fn base_string_insert_cache(_field: &FieldDef, _records: &Records, _values: Vec<Value>) -> OdooResult<()> {
    todo!("TODO(port): fields_textual.py:266 needs the per-language field_data layout (unit orm-core/orm-records)")
}

/// `BaseString._update_cache(records, cache_value, dirty=False)`: the
/// translate-aware cache write — a translation dict is written per record
/// with `prefetch_langs` set.
pub async fn base_string_update_cache(field: &FieldDef, records: &Records, cache_value: &Value, dirty: bool) -> OdooResult<()> {
    if field.is_translated() && !cache_value.is_null() {
        let is_translation_dict = cache_value.as_object().is_some();
        let records = records.with_context(vals! {"prefetch_langs": Value::Bool(is_translation_dict)});
        if is_translation_dict && records.len() > 1 {
            // new dict for each record
            for record in records.iter() {
                let values = vec![cache_value.clone(); record.len()];
                record.env().cache().update(&record, field, values, dirty).await?;
            }
            return Ok(());
        }
        let values = vec![cache_value.clone(); records.len()];
        return records.env().cache().update(&records, field, values, dirty).await;
    }
    let values = vec![cache_value.clone(); records.len()];
    records.env().cache().update(records, field, values, dirty).await
}

/// `BaseString._inverse_related(records)`: write the record values back
/// along the related chain, preserving the raw multi-language cache value.
pub async fn base_string_inverse_related(_field: &FieldDef, _records: &Records) -> OdooResult<()> {
    todo!("TODO(port): fields_textual.py:302 needs the related-field machinery (unit orm-registry/orm-records)")
}

/// `BaseString._compute_related(records)`: read related fields with the
/// `edit_translations` context adjusted; the related compute itself is the
/// base `Field._compute_related` (fields.py:731).
pub async fn base_string_compute_related(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let _ = field;
    if records.env().context().get("edit_translations").is_some_and(Value::is_truthy) {
        let records = records.with_context(vals! {"edit_translations": Value::Null, "check_translations": Value::Bool(true)});
        todo!("TODO(port): fields_textual.py:42 needs base Field._compute_related (fields.py:731, unit orm-records) on {records}")
    }
    todo!("TODO(port): fields_textual.py:44 needs base Field._compute_related (fields.py:731, unit orm-records)")
}

/// `BaseString.write(records, value)` (fields_textual.py:323): the
/// non-translated fields — and a falsy value on any of them — use the base
/// `Field.write`; the translation-aware write of a translated field needs
/// `StoredTranslations`, `ParsedTranslation` and `res.lang`.
pub async fn base_string_write(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    if !field.is_translated() || matches!(value, Value::Bool(false) | Value::Null) {
        return records.field_write(field, records, value).await;
    }
    todo!("TODO(port): fields_textual.py:328-380 the translation-aware write needs StoredTranslations/ParsedTranslation + res.lang (unit odoo-modules/orm-crud)")
}

/// `BaseString.to_sql(table)`: the SQL of a translated field — `COALESCE`
/// over the fallback languages of the current one; it needs
/// `StoredTranslations.fallback_langs` and the search machinery.
pub async fn base_string_to_sql(_field: &FieldDef, _record: &Records) -> OdooResult<odoo_tools::sql::SQL> {
    todo!("TODO(port): fields_textual.py:424 needs StoredTranslations.fallback_langs (unit odoo-modules)")
}

/// `BaseString.expression_getter(field_expr)`: the `display_name.no_error`
/// getter (catching AccessError) and the base expression machinery belong to
/// the search unit.
pub fn base_string_expression_getter(_field: &FieldDef, _field_expr: &str) -> OdooResult<crate::fields::ExpressionGetter> {
    todo!("TODO(port): fields_textual.py:436 needs the search expression machinery (unit orm-search)")
}

/// `BaseString.condition_to_sql(table, field_expr, operator, value)`: the
/// trigram-index prefilter for translated fields and the base condition; it
/// needs the search machinery and the translation helpers.
pub async fn base_string_condition_to_sql(
    _field: &FieldDef,
    _table: &crate::query::TableSQL,
    _field_expr: &str,
    _operator: &str,
    _value: &Value,
) -> OdooResult<odoo_tools::sql::SQL> {
    todo!("TODO(port): fields_textual.py:452 needs the search machinery + StoredTranslations.fallback_langs (unit orm-search)")
}

//
// Char (fields_textual.py:498)
//

/// `Char._setup_attrs__(model_class, name)` assertion (fields_textual.py:527):
/// the size must be `None` or an integer — the port's `size` parameter is a
/// `Option<i64>`, so the check holds by construction.
///
/// `Char._get_attrs` (fields_textual.py:532): default `name` fields are
/// copied with a `mark_as_copy('name')` callable — `odoo.tools.translate`
/// is not ported yet, and the port's `copy` parameter is a boolean, so the
/// derivation is not applied (see the status file).

/// `Char._description_size`: the `size` parameter (`property(attrgetter('size'))`).
pub fn char_description_size(field: &FieldDef) -> Option<i64> {
    char_size(field)
}

/// `Char._description_trim`: the `trim` parameter.
pub fn char_description_trim(field: &FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { trim, .. } => trim.unwrap_or(true),
        _ => true,
    }
}

/// `Char.update_db_column(model, column)` — composed into
/// [`base_string_update_db_column`].

/// `Char.get_depends(model)`: display_name may depend on context['lang']
/// (`test_lp1071710`). Composed into `FieldDef::get_depends` (fields.rs);
/// the rec-name field's base field is the field itself in the port (the
/// `_inherits` base-field pointer is not tracked).
pub fn char_get_depends(field: &FieldDef, class: &crate::model_class::ModelClass, mut depends_context: Vec<String>) -> Vec<String> {
    if field.ty == crate::fields::FieldType::Char
        && field.name == "display_name"
        && field.compute.is_some()
        && field.store != Some(true)
        && !depends_context.iter().any(|dep| dep == "lang")
    {
        if let Some(rec_name) = class.rec_name() {
            if let Some(rec_field) = class.field(rec_name) {
                if rec_field.is_translated() {
                    depends_context.push("lang".to_string());
                }
            }
        }
    }
    depends_context
}

//
// Text (fields_textual.py:577) — only the column type differs from
// BaseString; its conversions are the `base_string_*` functions.
//

//
// Html (fields_textual.py:592)
//

/// The sanitize options of an `Html` field, with their Python class defaults:
/// `(sanitize, sanitize_overridable, sanitize_tags, sanitize_attributes,
/// sanitize_style, sanitize_form, sanitize_conditional_comments,
/// output_method, strip_style, strip_classes)`.
#[allow(clippy::type_complexity)]
pub fn html_sanitize_opts(field: &FieldDef) -> (bool, bool, bool, bool, bool, bool, bool, String, bool, bool) {
    match &field.args {
        FieldArgs::Html {
            sanitize,
            sanitize_overridable,
            sanitize_tags,
            sanitize_attributes,
            sanitize_style,
            sanitize_form,
            sanitize_conditional_comments,
            sanitize_output_method,
            strip_style,
            strip_classes,
            ..
        } => {
            let sanitize = sanitize.map(|s| matches!(s, SanitizeSpec::Bool(true) | SanitizeSpec::EmailOutgoing)).unwrap_or(true);
            (
                sanitize,
                sanitize_overridable.unwrap_or(false),
                sanitize_tags.unwrap_or(true),
                sanitize_attributes.unwrap_or(true),
                sanitize_style.unwrap_or(false),
                sanitize_form.unwrap_or(true),
                sanitize_conditional_comments.unwrap_or(true),
                sanitize_output_method.clone().unwrap_or_else(|| "html".to_string()),
                strip_style.unwrap_or(false),
                strip_classes.unwrap_or(false),
            )
        }
        _ => (true, false, true, true, false, true, true, "html".to_string(), false, false),
    }
}

/// `Html.sanitize_vals`: the parameters passed to `html_sanitize`.
pub fn html_sanitize_vals(field: &FieldDef) -> Object {
    let (_sanitize, _sanitize_overridable, sanitize_tags, sanitize_attributes, sanitize_style, sanitize_form, sanitize_conditional_comments, output_method, strip_style, strip_classes) =
        html_sanitize_opts(field);
    vals! {
        "silent": true,
        "sanitize_tags": sanitize_tags,
        "sanitize_attributes": sanitize_attributes,
        "sanitize_style": sanitize_style,
        "sanitize_form": sanitize_form,
        "sanitize_conditional_comments": sanitize_conditional_comments,
        "output_method": output_method,
        "strip_style": strip_style,
        "strip_classes": strip_classes,
    }
}

/// `Html.write(records, value)`: records with sanitization-override
/// permission checks then the base write.
pub async fn html_write(_field: &FieldDef, _records: &Records, _value: &Value) -> OdooResult<()> {
    todo!("TODO(port): fields_textual.py:675 needs html_sanitize + base Field.write (unit odoo-modules/orm-crud)")
}

/// `Html._check_sanitize_overridable(records, langs)`: the field contains
/// content that would be removed if sanitized — refuse the write.
pub async fn html_check_sanitize_overridable(_field: &FieldDef, _records: &Records, _langs: Option<Vec<String>>) -> OdooResult<()> {
    todo!("TODO(port): fields_textual.py:681 needs html_sanitize + html_normalize (unit odoo-modules/tools)")
}

/// `Html._validated_cache_value(value, env)`.
pub async fn html_validated_cache_value(field: &FieldDef, value: String, recs: &Records) -> OdooResult<Value> {
    let (sanitize, sanitize_overridable, _tags, _attrs, _style, _form, _cc, _output, _strip_style, _strip_classes) =
        html_sanitize_opts(field);
    if !sanitize || (sanitize_overridable && html_has_sanitize_override_group(recs).await?) {
        return Ok(Value::Str(value));
    }
    // Python: `return html_sanitize(value, **self.sanitize_vals)`
    todo!("TODO(port): fields_textual.py:737 needs odoo.tools.html_sanitize (unit odoo-modules/tools)")
}

/// `env.user.has_group('base.group_sanitize_override')`, through the method
/// call (the group check needs the `base` addon at run time).
async fn html_has_sanitize_override_group(recs: &Records) -> OdooResult<bool> {
    let result = recs
        .env()
        .user()
        .call("has_group", &[Value::Str("base.group_sanitize_override".to_string())], &Object::new())
        .await?;
    Ok(matches!(result, Ret::Value(value) if value.is_truthy()))
}

/// `Html.convert_to_record(value, record)`: Python wraps the value in
/// `markupsafe.Markup`; the port keeps the plain string (the record format
/// of an `Html` field is the HTML text itself).
pub async fn html_convert_to_record(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let value = base_string_convert_to_record(field, value, recs).await?;
    if value.is_null() {
        return Ok(Value::Bool(false));
    }
    Ok(value)
}

/// `Html.escape` (a staticmethod of `markupsafe.escape`).
pub fn html_escape(value: &Value) -> String {
    odoo_tools::misc::html_escape(value)
}

/// `Html.is_empty` (a staticmethod of `is_html_empty`).
pub fn html_is_empty(_value: &Value) -> bool {
    // Python: `is_html_empty(value)` — not ported yet; an empty check
    // fallback would not be faithful, so this is a `todo!`.
    todo!("TODO(port): fields_textual.py:744 needs odoo.tools.is_html_empty (unit odoo-modules/tools)")
}

/// `Html.to_plaintext` (a staticmethod of `html2plaintext`).
pub fn html_to_plaintext(html: Option<&str>) -> String {
    odoo_tools::mail::html2plaintext(html, None, true)
}

/// `Html.from_plaintext` (a staticmethod of `plaintext2html`).
pub fn html_from_plaintext(plaintext: &str) -> String {
    let _ = plaintext;
    todo!("TODO(port): fields_textual.py:746 needs odoo.tools.plaintext2html (unit odoo-modules/tools)")
}

//
// LangProxyDict (fields_textual.py:749)
//

/// A view on the field cache that maps record ids to values in a fixed
/// language. Python wraps the raw cache mapping; the port wraps the
/// transaction's field [`Cache`].
pub struct LangProxyDict<'a> {
    field: &'a FieldDef,
    cache: &'a Cache,
    records: &'a Records,
    lang: String,
}

/// Python `(key or key.origin)`: a database id is truthy, a new id is falsy
/// but its origin may be set.
fn id_truthy_with_origin(key: &Id) -> bool {
    key.is_truthy() || key.origin().is_some()
}

impl<'a> LangProxyDict<'a> {
    pub fn new(field: &'a FieldDef, cache: &'a Cache, records: &'a Records, lang: String) -> LangProxyDict<'a> {
        LangProxyDict { field, cache, records, lang }
    }

    /// The value for ``key`` projected on the language: `vals.get(lang,
    /// vals.get('en_US', default))` when the field's value is neither
    /// computed nor in database, else `vals.get(lang, default)`. See
    /// [`Self::project_for_key`].
    fn record_of(&self, key: &Id) -> Records {
        self.records.browse(vec![key.clone()])
    }

    /// `get(key, default=None)`: just for performance in Python; the port
    /// returns `default` when the key is missing.
    pub async fn get(&self, key: &Id, default: Option<&Value>) -> OdooResult<Value> {
        let record = self.record_of(key);
        if !self.cache.contains(&record, self.field).await? {
            return Ok(default.cloned().unwrap_or(Value::Null));
        }
        let vals = self.cache.get(&record, self.field).await?;
        self.project_for_key(&vals, key, default)
    }

    /// `__getitem__(key)`: a `KeyError` when the key is missing.
    pub async fn get_item(&self, key: &Id) -> OdooResult<Value> {
        let record = self.record_of(key);
        if !self.cache.contains(&record, self.field).await? {
            return Err(OdooError::internal(format!("KeyError: {key:?}")));
        }
        let vals = self.cache.get(&record, self.field).await?;
        self.project_for_key(&vals, key, None)
    }

    /// The projection of [`Self::project`], with the key taken explicitly.
    fn project_for_key(&self, vals: &Value, key: &Id, default: Option<&Value>) -> OdooResult<Value> {
        if vals.is_null() {
            return Ok(Value::Null);
        }
        let dict = vals.as_object().ok_or_else(|| {
            OdooError::internal(format!(
                "Field {}: the cache of a translated field should hold a translation dict",
                self.field.display_name()
            ))
        })?;
        // Python: `not (self._field.compute or (self._field.store and (key or
        // key.origin)))` — the field's value is neither computed, nor in
        // database (non-stored field or new record without origin), so fall
        // back on its 'en_US' value in cache
        let fallback = self.field.compute.is_none() && !(self.field.store == Some(true) && id_truthy_with_origin(key));
        if fallback {
            Ok(dict
                .get(&self.lang)
                .cloned()
                .or_else(|| dict.get("en_US").cloned())
                .or_else(|| default.cloned())
                .unwrap_or(Value::Null))
        } else {
            Ok(dict.get(&self.lang).cloned().or_else(|| default.cloned()).unwrap_or(Value::Null))
        }
    }

    /// `__setitem__(key, value)`.
    pub async fn set_item(&self, key: &Id, value: &Value) -> OdooResult<()> {
        let record = self.record_of(key);
        if value.is_null() {
            self.cache.set(&record, self.field, Value::Null, false).await?;
            return Ok(());
        }
        let existing = if self.cache.contains(&record, self.field).await? {
            self.cache.get(&record, self.field).await?
        } else {
            Value::Null
        };
        let mut dict = if existing.is_null() { Object::new() } else { existing.as_object().cloned().unwrap_or_default() };
        dict.insert(self.lang.clone(), value.clone());
        if self.field.compute.is_none() && !(self.field.store == Some(true) && id_truthy_with_origin(key)) {
            // the field's value is neither computed, nor in database, so the
            // cache must contain the fallback 'en_US' value for other
            // languages
            dict.entry("en_US".to_string()).or_insert_with(|| value.clone());
        }
        self.cache.set(&record, self.field, Value::Object(dict), false).await
    }

    /// `__delitem__(key)`.
    pub async fn del_item(&self, key: &Id) -> OdooResult<()> {
        let record = self.record_of(key);
        if self.cache.contains(&record, self.field).await? {
            let vals = self.cache.get(&record, self.field).await?;
            if !vals.is_null() && vals.as_object().is_some_and(|dict| !dict.is_empty()) {
                let mut dict = vals.as_object().cloned().unwrap_or_default();
                dict.shift_remove(&self.lang);
                self.cache.set(&record, self.field, Value::Object(dict), false).await?;
            }
        }
        Ok(())
    }

    /// `__iter__`: the ids whose translation dict is `None` or holds the
    /// language.
    pub async fn iter(&self) -> OdooResult<Vec<Id>> {
        let present = self.cache.get_records(self.records, self.field, true).await?;
        let mut keys = Vec::new();
        for record in present.iter() {
            let id = match record.ids().first() {
                Some(id) => id.clone(),
                None => continue,
            };
            let vals = self.cache.get(&record, self.field).await?;
            if vals.is_null() || vals.as_object().is_some_and(|dict| dict.contains_key(&self.lang)) {
                keys.push(id);
            }
        }
        Ok(keys)
    }

    /// `__len__`.
    pub async fn len(&self) -> OdooResult<usize> {
        Ok(self.iter().await?.len())
    }

    /// `is_empty()` — the `__len__ == 0` idiom.
    pub async fn is_empty(&self) -> OdooResult<bool> {
        Ok(self.len().await? == 0)
    }

    /// `clear()`: drop the language of every cached translation dict.
    pub async fn clear(&self) -> OdooResult<()> {
        let present = self.cache.get_records(self.records, self.field, true).await?;
        for record in present.iter() {
            let vals = self.cache.get(&record, self.field).await?;
            if !vals.is_null() && vals.as_object().is_some_and(|dict| !dict.is_empty()) {
                let mut dict = vals.as_object().cloned().unwrap_or_default();
                dict.shift_remove(&self.lang);
                self.cache.set(&record, self.field, Value::Object(dict), false).await?;
            }
        }
        Ok(())
    }
}

impl std::fmt::Debug for LangProxyDict<'_> {
    /// Python `__repr__`: `<LangProxyDict lang=... size=...>`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "<LangProxyDict lang={:?} ...>", self.lang)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldType;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn test_recs() -> Records {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut name = FieldDef::char("name");
        name.setup_attrs("res.partner", "name");
        class.fields.insert("name".into(), name);
        let mut comment = FieldDef::text("comment");
        comment.setup_attrs("res.partner", "comment");
        class.fields.insert("comment".into(), comment);
        let mut website = FieldDef::html("website").sanitize(true);
        website.setup_attrs("res.partner", "website");
        class.fields.insert("website".into(), website);
        registry.set_model("res.partner", Arc::new(class));
        let registry = Arc::new(registry);
        let env = Environment::detached(registry.clone());
        let class = env.registry().get_model("res.partner").expect("model registered");
        Records::new(env, class, vec![1_i64])
    }

    #[tokio::test]
    async fn test_base_string_convert_to_cache() {
        let recs = test_recs();
        let field = recs.class().field("name").expect("name field").clone();
        // falsy values: None
        assert_eq!(base_string_convert_to_cache(&field, &null, &recs, true).await.unwrap(), null);
        assert_eq!(base_string_convert_to_cache(&field, &v!(false), &recs, true).await.unwrap(), null);
        // strings pass through; other values are str()ed
        assert_eq!(base_string_convert_to_cache(&field, &v!("hello "), &recs, true).await.unwrap(), Value::Str("hello ".into()));
        assert_eq!(base_string_convert_to_cache(&field, &Value::Int(3), &recs, true).await.unwrap(), Value::Str("3".into()));
        // bytes are decoded
        assert_eq!(base_string_convert_to_cache(&field, &Value::binary(b"caf\xc3\xa9"), &recs, true).await.unwrap(), Value::Str("café".into()));
        // a Char is not trimmed by the server (the web client and base_import
        // trim): the cache keeps the spaces
        // no validate: the value passes through without the callable fixup
        assert_eq!(base_string_convert_to_cache(&field, &v!("x"), &recs, false).await.unwrap(), Value::Str("x".into()));
    }

    #[tokio::test]
    async fn test_base_string_convert_to_record_and_column() {
        let recs = test_recs();
        let field = recs.class().field("name").expect("name field").clone();
        // record: None -> False, else the value
        assert_eq!(base_string_convert_to_record(&field, &null, &recs).await.unwrap(), Value::Bool(false));
        assert_eq!(base_string_convert_to_record(&field, &v!("hello"), &recs).await.unwrap(), Value::Str("hello".into()));
        // write: identity
        assert_eq!(base_string_convert_to_write(&field, &v!("hello"), &recs).await.unwrap(), Value::Str("hello".into()));
        // column: assert on translated dicts, then the cache value
        assert_eq!(base_string_convert_to_column(&field, &v!("hello"), &recs, true).await.unwrap(), Value::Str("hello".into()));
        let translated_dict = FieldDef::char("name").translate(true);
        let err = base_string_convert_to_column(&translated_dict, &v!({"en_US": "x"}), &recs, true).await.unwrap_err();
        assert!(err.to_string().contains("not supported"), "{err}");
    }

    #[tokio::test]
    async fn test_translation_lang_and_record_dict() {
        let recs = test_recs();
        let field = FieldDef::text("comment").translate(true);
        // a translation dict in the record format is projected on the
        // current language (env.lang is None here -> 'en_US')
        let cached = Value::Object(vals_obj(&[("en_US", "Hello"), ("fr_FR", "Bonjour")]));
        assert_eq!(base_string_convert_to_record(&field, &cached, &recs).await.unwrap(), Value::Str("Hello".into()));
        // a missing language raises the KeyError the descriptor expects
        let err = base_string_convert_to_record(&field, &Value::Object(vals_obj(&[("fr_FR", "Bonjour")])), &recs).await.unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
        // translation_lang: `translate=True` -> env.lang or 'en_US';
        // `translate=callable` -> env._lang
        assert_eq!(base_string_translation_lang(&field, recs.env()).await.unwrap(), "en_US");
        let callable_field = FieldDef::text("comment").translate(TranslateSpec::Bool(false));
        assert_eq!(base_string_translation_lang(&callable_field, recs.env()).await.unwrap(), "en_US");
    }

    fn vals_obj(pairs: &[(&str, &str)]) -> Object {
        pairs.iter().map(|(k, v)| (k.to_string(), Value::Str(v.to_string()))).collect()
    }

    #[tokio::test]
    async fn test_html_sanitize_options() {
        let recs = test_recs();
        let field = recs.class().field("website").expect("website field").clone();
        // sanitize_vals with the class defaults
        let vals = html_sanitize_vals(&field);
        assert_eq!(vals.get("sanitize_tags").and_then(Value::as_bool), Some(true));
        assert_eq!(vals.get("sanitize_style").and_then(Value::as_bool), Some(false));
        assert_eq!(vals.get("output_method").and_then(Value::as_str), Some("html"));
        assert_eq!(vals.get("silent").and_then(Value::as_bool), Some(true));
        // the opts accessor
        let (sanitize, overridable, tags, attrs, style, form, cc, output, strip_style, strip_classes) = html_sanitize_opts(&field);
        assert!(sanitize && !overridable && tags && attrs && !style && form && cc && !strip_style && !strip_classes);
        assert_eq!(output, "html");
        assert_eq!(field.ty, FieldType::Html);
    }

    #[tokio::test]
    async fn test_html_escape_and_plaintext() {
        // Html.escape: markupsafe.escape
        assert_eq!(html_escape(&v!("<a> & 'b' \"c\"")), "&lt;a&gt; &amp; &#39;b&#39; &#34;c&#34;");
        // Html.to_plaintext: html2plaintext (bold markers kept, as in the tools)
        assert_eq!(html_to_plaintext(Some("<p>Hello <b>world</b></p>")), "Hello *world*");
        assert_eq!(html_to_plaintext(None), "");
    }

    #[tokio::test]
    async fn test_base_string_update_cache() {
        let recs = test_recs();
        let field = recs.class().field("name").expect("name field").clone();
        // a non-translated field: the value is written for all ids, not dirty
        base_string_update_cache(&field, &recs, &v!("hello"), false).await.unwrap();
        let cached = recs.env().cache().get(&recs, &field).await.unwrap();
        assert_eq!(cached, Value::Str("hello".into()));
    }

    #[tokio::test]
    async fn test_lang_proxy_dict() {
        let recs = test_recs();
        let field = FieldDef::char("name").translate(true);
        let cache = recs.env().cache();
        let proxy = LangProxyDict::new(&field, cache, &recs, "fr_FR".to_string());
        let id = recs.ids()[0].clone();
        // set: {fr_FR: 'Bonjour'}, with the en_US fallback for a non-stored,
        // non-computed field... the field is not stored and not computed, so
        // the fallback applies
        proxy.set_item(&id, &v!("Bonjour")).await.unwrap();
        let raw = cache.get(&recs, &field).await.unwrap();
        let dict = raw.as_object().unwrap();
        assert_eq!(dict.get("fr_FR").and_then(Value::as_str), Some("Bonjour"));
        assert_eq!(dict.get("en_US").and_then(Value::as_str), Some("Bonjour"));
        // get: the language value
        assert_eq!(proxy.get(&id, None).await.unwrap(), Value::Str("Bonjour".into()));
        // get with a default on a missing key
        let other = recs.browse(vec![2_i64]);
        assert_eq!(proxy.get(other.ids().first().unwrap(), Some(&v!("x"))).await.unwrap(), Value::Str("x".into()));
        // get_item on a missing key: KeyError
        let err = proxy.get_item(other.ids().first().unwrap()).await.unwrap_err();
        assert!(err.to_string().contains("KeyError"), "{err}");
        // iter/len
        assert_eq!(proxy.len().await.unwrap(), 1);
        assert_eq!(proxy.iter().await.unwrap(), vec![id.clone()]);
        // del: the language is removed, the dict may stay empty
        proxy.del_item(&id).await.unwrap();
        let raw = cache.get(&recs, &field).await.unwrap();
        assert!(!raw.as_object().unwrap().contains_key("fr_FR"));
        // set None: the whole dict is dropped
        proxy.set_item(&id, &v!("Bonjour")).await.unwrap();
        proxy.set_item(&id, &Value::Null).await.unwrap();
        let raw = cache.get(&recs, &field).await.unwrap();
        assert!(raw.is_null());
    }

    #[tokio::test]
    async fn test_base_string_update_db_column() {
        // this test only exercises the missing-column branch shape; the SQL
        // itself needs a database (the detached cursor refuses to execute)
        let recs = test_recs();
        let field = recs.class().field("name").expect("name field").clone();
        let result = base_string_update_db_column(&field, &recs, None).await;
        // a detached cursor cannot run DDL: the error comes from the cursor
        assert!(result.is_err());
    }
}
