//! Port of `odoo/addons/html_editor/models/html_field_history_mixin.py` (unit
//! html_editor-mdl-diff_utils): the abstract model versioning the html fields
//! of the models that inherit it.
//!
//! The recordsets Python keeps in `rec_db_contents` travel as field values;
//! the history itself is a `fields.Json` dict `{field: [revision, ...]}` with
//! the newest revision first.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

use super::diff_utils::{apply_patch, generate_comparison, generate_patch, generate_unified_diff};

/// `_html_field_history_size_limit` (html_field_history_mixin.py:12): the
/// class attribute capping the number of revisions kept per field.
///
/// The port has no per-model override slot for class attributes, so concrete
/// models setting `_html_field_history_size_limit` on themselves are not seen
/// (the Python default below is what `write` reads) — see the status file.
pub const HTML_FIELD_HISTORY_SIZE_LIMIT: i64 = 300;

/// `html.field.history.mixin` (a `models.AbstractModel`).
pub struct HtmlFieldHistoryMixin;

impl ModelDef for HtmlFieldHistoryMixin {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("html.field.history.mixin")
            .description("Field html History")
            .abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // html_field_history = fields.Json("History data", prefetch=False, readonly=True)
            FieldDef::json("html_field_history")
                .string("History data")
                .prefetch(false)
                .readonly(true),
            // html_field_history_metadata = fields.Json("History metadata", compute="_compute_metadata")
            FieldDef::json("html_field_history_metadata")
                .string("History metadata")
                .compute("_compute_metadata"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_versioned_fields", _get_versioned_fields).model(),
            // @api.depends("html_field_history")
            Method::new("_compute_metadata", _compute_metadata).depends(&["html_field_history"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new(
                "html_field_history_get_content_at_revision",
                html_field_history_get_content_at_revision,
            ),
            Method::new(
                "html_field_history_get_comparison_at_revision",
                html_field_history_get_comparison_at_revision,
            ),
            Method::new(
                "html_field_history_get_unified_diff_at_revision",
                html_field_history_get_unified_diff_at_revision,
            ),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model _get_versioned_fields(self)` (html_field_history_mixin.py:21):
    /// this method should be overriden.
    ///
    /// :return: a list of name of the fields to be versioned
    async fn _get_versioned_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `@api.depends("html_field_history") _compute_metadata(self)`
    /// (html_field_history_mixin.py:29): the history metadata — every
    /// revision dict without its `patch` entry.
    async fn _compute_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for rec in recs.iter() {
            let mut history_metadata: Option<Value> = None;
            let history = rec.get("html_field_history").await?;
            if history.is_truthy() {
                let mut metadata_obj = Object::new();
                let history_obj = history.as_object().ok_or_else(|| {
                    OdooError::internal(format!(
                        "html_field_history of {} is not a dict",
                        rec.model_name()
                    ))
                })?;
                for (field_name, revisions) in history_obj {
                    let mut flagged: Vec<Value> = Vec::new();
                    let revisions = revisions.as_slice().ok_or_else(|| {
                        OdooError::internal(format!(
                            "html_field_history[{field_name:?}] of {} is not a list",
                            rec.model_name()
                        ))
                    })?;
                    for revision in revisions {
                        // metadata = revision.copy(); metadata.pop("patch")
                        let mut metadata = revision.as_object().cloned().ok_or_else(|| {
                            OdooError::internal(format!(
                                "a revision of html_field_history[{field_name:?}] of {} is not a dict",
                                rec.model_name()
                            ))
                        })?;
                        metadata.shift_remove("patch");
                        flagged.push(Value::Object(metadata));
                    }
                    metadata_obj.insert(field_name.clone(), Value::from(flagged));
                }
                history_metadata = Some(Value::Object(metadata_obj));
            }
            rec.set("html_field_history_metadata", history_metadata.unwrap_or(null)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `@api.model_create_multi create(self, vals_list)` (html_field_history_mixin.py:43):
    /// the history is never written through `create`.
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", v!([]))?;
        p.done()?;

        // return super().create(vals_list)
        cx.call_super(recs, &[create_without_history(&vals_list)], kwargs).await
    }
}

/// The body of `create`: `vals.pop('html_field_history', None)` for every
/// values dict of the list (the Python mutates the caller's dicts; the port
/// returns a cleaned copy).
fn create_without_history(vals_list: &Value) -> Value {
    match vals_list {
        Value::Array(items) => {
            let mut items = items.clone();
            for vals in items.iter_mut() {
                if let Some(vals_obj) = vals.as_object_mut() {
                    vals_obj.shift_remove("html_field_history");
                }
            }
            Value::Array(items)
        }
        other => other.clone(),
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (html_field_history_mixin.py:48): generate a patch
    /// revision for every versioned field the values change.
    ///
    /// The second, per-record write of the new revisions goes through the
    /// `super(HtmlFieldHistoryMixin, rec).write(extra_vals)` of the Python
    /// source: the next implementation of the chain is called directly with
    /// the extra values (the `MethodCtx` cannot re-run it with other
    /// arguments through `call_super`).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = match p.get::<Value>("vals", Value::Object(Object::new()))? {
            Value::Object(vals) => vals,
            other => {
                return Err(OdooError::internal(format!(
                    "write values must be a dict, got {}",
                    other.py_repr()
                )))
            }
        };
        p.done()?;

        let mut rec_db_contents: Object = Object::new();
        if vals.contains_key("html_field_history") {
            vals.shift_remove("html_field_history");
        }
        // versioned_fields = self._get_versioned_fields()
        let versioned_value = recs.call("_get_versioned_fields", &[], &Object::new()).await?;
        let versioned_value = ret_value(versioned_value)?;
        let versioned_fields: Vec<String> = versioned_value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|value| value.as_str().map(String::from))
            .collect();
        // vals_contain_versioned_fields = set(vals).intersection(versioned_fields)
        let vals_contain_versioned_fields: Vec<&String> = versioned_fields
            .iter()
            .filter(|field| vals.contains_key(field.as_str()))
            .collect();

        if !vals_contain_versioned_fields.is_empty() {
            for rec in recs.iter() {
                // rec_db_contents[rec.id] = {f: rec[f] for f in versioned_fields}
                let mut contents = Object::new();
                for field in &versioned_fields {
                    let value = rec.get(field).await?;
                    contents.insert(field.clone(), value);
                }
                let id = rec.id()?.to_value().to_string();
                rec_db_contents.insert(id, Value::Object(contents));
            }
        }

        // Call super().write before generating the patch to be sure we perform
        // the diff on sanitized data
        let mut write_result =
            cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;

        if vals_contain_versioned_fields.is_empty() {
            return Ok(write_result);
        }

        // allow mutlti record write
        for rec in recs.iter() {
            let mut new_revisions = false;
            let class = rec.class().clone();
            // fields_data = self.env[rec._name]._fields
            for field in &versioned_fields {
                if vals.contains_key(field.as_str()) && !field_is_sanitize(&class, field)? {
                    // raise ValidationError(
                    //     "Ensure all versioned fields ( %s ) in model %s are declared as sanitize=True"
                    //     % (str(versioned_fields), rec._name)
                    // )
                    return Err(OdooError::validation(format!(
                        "Ensure all versioned fields ( {} ) in model {} are declared as sanitize=True",
                        python_set_repr(&versioned_fields),
                        rec.model_name(),
                    )));
                }
            }

            // history_revs = rec.html_field_history or {}
            let history = rec.get("html_field_history").await?;
            let mut history_revs = match &history {
                Value::Object(history) if !history.is_empty() => history.clone(),
                _ => Object::new(),
            };

            for field in &versioned_fields {
                // new_content = rec[field] or ""
                let new_value = rec.get(field).await?;
                let new_content = string_or_empty(&new_value)?;
                let revisions = history_revs
                    .entry(field.clone())
                    .or_insert_with(|| v!([]));

                // old_content = rec_db_contents[rec.id][field] or ""
                let id = rec.id()?.to_value().to_string();
                let contents = rec_db_contents.get(&id).ok_or_else(|| {
                    OdooError::internal(format!(
                        "KeyError: {} (the contents of the record were not read)",
                        Value::from(id.as_str()).py_repr()
                    ))
                })?;
                let old_value = contents.get(field).cloned().unwrap_or(null);
                let old_content = string_or_empty(&old_value)?;

                if new_content != old_content {
                    new_revisions = true;
                    let patch = generate_patch(&new_content, &old_content)?;
                    // revision_id = (history_revs[field][0]["revision_id"] + 1)
                    //     if history_revs[field] else 1
                    let revision_id = match revisions.as_slice().and_then(|items| items.first()) {
                        Some(first) => {
                            let previous = first.get("revision_id").and_then(Value::as_i64);
                            previous.ok_or_else(|| {
                                OdooError::internal("a revision has no 'revision_id' entry")
                            })? + 1
                        }
                        None => 1,
                    };
                    // history_revs[field].insert(0, {...})
                    let mut revision = Object::new();
                    revision.insert("patch".to_string(), Value::from(patch));
                    revision.insert("revision_id".to_string(), Value::from(revision_id));
                    // "create_date": self.env.cr.now().isoformat()
                    let now = rec.env().cr().now().await?;
                    revision.insert("create_date".to_string(), Value::from(py_isoformat(&now)));
                    revision.insert("create_uid".to_string(), Value::from(rec.env().uid()));
                    let user_name = rec.env().user().get("name").await?;
                    revision.insert("create_user_name".to_string(), user_name);
                    let items = revisions
                        .as_slice()
                        .map(|items| items.to_vec())
                        .unwrap_or_default();
                    let mut new_items = vec![Value::Object(revision)];
                    new_items.extend(items);
                    // limit = rec._html_field_history_size_limit
                    // history_revs[field] = history_revs[field][:limit]
                    let limit = HTML_FIELD_HISTORY_SIZE_LIMIT.max(0) as usize;
                    new_items.truncate(limit);
                    history_revs.insert(field.clone(), Value::from(new_items));
                }
            }
            // Call super().write again to include the new revision
            if new_revisions {
                let extra_vals = vals! {"html_field_history": Value::Object(history_revs)};
                // write_result = super(HtmlFieldHistoryMixin, rec).write(extra_vals) and write_result
                let chain = rec.class().method_chain("write").ok_or_else(|| {
                    OdooError::internal("the model has no 'write' method chain")
                })?;
                let next = cx.index() + 1;
                let func = chain.get(next).ok_or_else(|| {
                    OdooError::internal(
                        "no super implementation of method \"write\" (already at the last one of the chain)",
                    )
                })?
                .func;
                let mut super_ctx = MethodCtx::new(Arc::clone(chain), next);
                let second = func(&rec, &[Value::Object(extra_vals)], &Object::new(), &mut super_ctx).await?;
                // Python `and`: the first falsy operand wins
                if !ret_is_truthy(&second)? {
                    write_result = second;
                }
            }
        }

        Ok(write_result)
    }
}

odoo_orm::method! {
    /// `html_field_history_get_content_at_revision(self, field_name, revision_id)`
    /// (html_field_history_mixin.py:114): get the requested field content
    /// restored at the revision_id.
    ///
    /// :param field_name: the name of the field
    /// :param revision_id: id of the last revision to restore
    ///
    /// :return: the restored content
    async fn html_field_history_get_content_at_revision(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let revision_id: i64 = p.get("revision_id", 0)?;
        p.done()?;
        recs.ensure_one()?;

        // revisions = [i for i in self.html_field_history[field_name]
        //              if i["revision_id"] >= revision_id]
        let history = recs.get("html_field_history").await?;
        let history_obj = history.as_object().ok_or_else(|| {
            OdooError::internal(
                "TypeError: 'NoneType' object is not subscriptable (the record has no html_field_history)",
            )
        })?;
        let revisions_value = history_obj.get(&field_name).ok_or_else(|| {
            OdooError::internal(format!(
                "KeyError: {}",
                Value::from(field_name.as_str()).py_repr()
            ))
        })?;
        let revisions = revisions_value.as_slice().ok_or_else(|| {
            OdooError::internal(format!(
                "TypeError: html_field_history[{field_name:?}] is not a list"
            ))
        })?;
        let revisions: Vec<&Value> = revisions
            .iter()
            .filter(|revision| {
                revision
                    .get("revision_id")
                    .and_then(Value::as_i64)
                    .map(|id| id >= revision_id)
                    .unwrap_or(false)
            })
            .collect();

        // content = self[field_name] or ""
        let content_value = recs.get(&field_name).await?;
        let mut content = string_or_empty(&content_value)?;
        for revision in revisions {
            let patch = revision
                .get("patch")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    OdooError::internal(format!(
                        "KeyError: 'patch' (a revision of {field_name:?} has no patch entry)"
                    ))
                })?;
            content = apply_patch(&content, patch)?;
        }

        Ok(Ret::Value(Value::from(content)))
    }
}

odoo_orm::method! {
    /// `html_field_history_get_comparison_at_revision(self, field_name, revision_id)`
    /// (html_field_history_mixin.py:135): for the requested field,
    /// Get a comparison between the current content of the field and the
    /// content restored at the requested revision_id.
    ///
    /// :param field_name: the name of the field
    /// :param revision_id: id of the last revision to compare
    ///
    /// :return: the comparison
    async fn html_field_history_get_comparison_at_revision(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let revision_id: i64 = p.get("revision_id", 0)?;
        p.done()?;
        recs.ensure_one()?;

        // restored_content = self.html_field_history_get_content_at_revision(
        //     field_name, revision_id)
        let restored = html_field_history_get_content_at_revision(
            recs,
            &[Value::from(field_name.as_str()), Value::from(revision_id)],
            &Object::new(),
            cx,
        )
        .await?;
        let restored = ret_value(restored)?;
        let restored = string_or_empty(&restored)?;

        // return generate_comparison(restored_content, self[field_name] or "")
        let current_value = recs.get(&field_name).await?;
        let current = string_or_empty(&current_value)?;
        Ok(Ret::Value(Value::from(generate_comparison(&restored, &current)?)))
    }
}

odoo_orm::method! {
    /// `html_field_history_get_unified_diff_at_revision(self, field_name, revision_id)`
    /// (html_field_history_mixin.py:152): for the requested field,
    /// Get a unified diff between the current content of the field and the
    /// content restored at the requested revision_id.
    ///
    /// :param field_name: the name of the field
    /// :param revision_id: id of the last revision to compare
    ///
    /// :return: the unified diff
    ///
    /// The Python `generate_unified_diff` prettifies the contents with
    /// BeautifulSoup (see the `diff_utils` submodule) — the seam surfaces
    /// here until the bs4 dependency exists.
    async fn html_field_history_get_unified_diff_at_revision(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let revision_id: i64 = p.get("revision_id", 0)?;
        p.done()?;
        recs.ensure_one()?;

        let restored = html_field_history_get_content_at_revision(
            recs,
            &[Value::from(field_name.as_str()), Value::from(revision_id)],
            &Object::new(),
            cx,
        )
        .await?;
        let restored = ret_value(restored)?;
        let restored = string_or_empty(&restored)?;

        // return generate_unified_diff(self[field_name] or "", restored_content)
        let current_value = recs.get(&field_name).await?;
        let current = string_or_empty(&current_value)?;
        Ok(Ret::Value(Value::from(generate_unified_diff(&current, &restored)?)))
    }
}

/// The `Value` of a `Ret` (the recordset case carries ids, like RPC does).
fn ret_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(records) => Ok(Value::from(records.int_ids()?)),
    }
}

/// Python truthiness of a `Ret` (a recordset is truthy when it is not empty).
fn ret_is_truthy(ret: &Ret) -> OdooResult<bool> {
    match ret {
        Ret::None => Ok(false),
        Ret::Value(value) => Ok(value.is_truthy()),
        Ret::Records(records) => Ok(!records.is_empty()),
    }
}

/// `value or ""` on a field value: the string, or `""` for a falsy value; a
/// truthy non-string is an internal error (Python would fail later in the
/// patch generator on a non-str).
fn string_or_empty(value: &Value) -> OdooResult<String> {
    if value.is_truthy() {
        value.as_str().map(String::from).ok_or_else(|| {
            OdooError::internal(format!(
                "TypeError: expected a string field value, got {}",
                value.py_repr()
            ))
        })
    } else {
        Ok(String::new())
    }
}

/// `fields_data[f].sanitize` — the sanitize flag of a field; the Python
/// `AttributeError` for a field that is not an html field, the `KeyError` for
/// a field missing from the model.
fn field_is_sanitize(
    class: &odoo_orm::model_class::ModelClass,
    field_name: &str,
) -> OdooResult<bool> {
    let field = class.fields.get(field_name).ok_or_else(|| {
        OdooError::internal(format!("KeyError: {field_name:?}"))
    })?;
    match &field.args {
        odoo_orm::fields::FieldArgs::Html { sanitize, .. } => Ok(!matches!(
            sanitize,
            Some(odoo_orm::fields::SanitizeSpec::Bool(false))
        )),
        _ => Err(OdooError::internal(format!(
            "AttributeError: the field {field_name:?} of {} has no attribute 'sanitize'",
            class.name
        ))),
    }
}

/// `str(versioned_fields)` — the Python `str()` of a set (the port keeps the
/// field order of `_get_versioned_fields`, Python's set order is arbitrary;
/// the items keep the Python single-quote repr).
fn python_set_repr(fields: &[String]) -> String {
    let items: Vec<String> = fields
        .iter()
        .map(|field| format!("'{field}'"))
        .collect();
    format!("{{{}}}", items.join(", "))
}

/// `datetime.isoformat()` of a naive datetime (`YYYY-MM-DDTHH:MM:SS` plus the
/// microseconds when they are not zero).
fn py_isoformat(dt: &chrono::NaiveDateTime) -> String {
    if dt.and_utc().timestamp_subsec_micros() == 0 {
        dt.format("%Y-%m-%dT%H:%M:%S").to_string()
    } else {
        dt.format("%Y-%m-%dT%H:%M:%S%.6f").to_string()
    }
}

/// The classes of this Python file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(HtmlFieldHistoryMixin)]
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    odoo_orm::method! {
        /// The `_get_versioned_fields` override of the test model: `body` is
        /// versioned.
        async fn test_versioned_fields(
            recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
        ) -> OdooResult<Ret> {
            let _ = recs;
            let p = Params::new(args, kwargs);
            p.done()?;
            Ok(Ret::Value(v!(["body"])))
        }
    }

    /// Compose a fixture model class: the mixin methods on a concrete
    /// `test.history` model with a versioned `body` field, plus the BaseModel
    /// chains (like the registry composition does). The `body` field is html
    /// with `sanitize=False` when asked, to exercise the write check.
    fn fixture_class(sanitize: bool) -> Arc<ModelClass> {
        let mut class = ModelClass::new("test.history", ModelMeta::new("test.history"));
        class.meta.log_access = false;
        let mut fields: Vec<FieldDef> = vec![FieldDef::id()];
        fields.extend(HtmlFieldHistoryMixin.fields());
        let body = if sanitize {
            FieldDef::html("body")
        } else {
            FieldDef::html("body").sanitize(false)
        };
        fields.push(body);
        for mut field in fields {
            let field_name = field.name.clone();
            field.setup_attrs("test.history", &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            match chains.iter_mut().find(|(name, _)| name == &method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for method in HtmlFieldHistoryMixin.methods() {
            match chains.iter_mut().find(|(name, _)| name == &method.name) {
                Some((_, methods)) => methods.insert(0, method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        // the override of the test model, most-derived
        match chains.iter_mut().find(|(name, _)| name == "_get_versioned_fields") {
            Some((_, methods)) => methods.insert(0, Method::new("_get_versioned_fields", test_versioned_fields).model()),
            None => chains.push((
                "_get_versioned_fields".to_string(),
                vec![Method::new("_get_versioned_fields", test_versioned_fields).model()],
            )),
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        Arc::new(class)
    }

    /// A registry with `test.history` on a null cursor.
    async fn history_env(sanitize: bool) -> Records {
        let mut registry = Registry::init("test_db_he_mixin", Vec::new());
        registry.set_model("test.history", fixture_class(sanitize));
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        env.model("test.history")
    }

    /// `_compute_metadata`: the revisions come back without their `patch`
    /// entry, null without history.
    #[tokio::test]
    async fn test_compute_metadata() {
        let recs = history_env(true).await;
        let rec = recs.browse(Id::Db(1));
        rec.update_cache(
            vals! {
                "html_field_history": v!({"body": v!([
                    v!({"patch": "R@0:<x", "revision_id": 1, "create_uid": 2}),
                ])}),
            },
            false,
        )
        .await
        .unwrap();

        let metadata = rec.call("_compute_metadata", &[], &Object::new()).await.unwrap();
        assert!(matches!(metadata, Ret::None));
        // the compute wrote the field value on the record
        let metadata = rec.get("html_field_history_metadata").await.unwrap();
        let body = metadata.get("body").and_then(Value::as_slice).unwrap();
        assert_eq!(body.len(), 1);
        assert!(body[0].get("patch").is_none(), "the patch entry is popped");
        assert_eq!(body[0].get("revision_id").and_then(Value::as_i64), Some(1));

        // no history: the metadata is None (null)
        let rec2 = recs.browse(Id::Db(2));
        rec2
            .update_cache(vals! {"html_field_history": null}, false)
            .await
            .unwrap();
        let metadata = rec2.call("_compute_metadata", &[], &Object::new()).await.unwrap();
        assert!(matches!(metadata, Ret::None));
        let metadata = rec2.get("html_field_history_metadata").await.unwrap();
        // Python caches `None` as `False` for the record format
        assert_eq!(metadata, Value::Bool(false));
    }

    /// `create` pops `html_field_history` from every values dict of the list.
    #[test]
    fn test_create_without_history() {
        let vals_list = v!([
            v!({"body": "<p>a</p>", "html_field_history": v!({"body": v!([])})}),
            v!({"body": "<p>b</p>"}),
        ]);
        let cleaned = create_without_history(&vals_list);
        let first = cleaned.as_slice().unwrap()[0].as_object().unwrap();
        assert!(first.get("html_field_history").is_none());
        assert_eq!(first.get("body").and_then(Value::as_str), Some("<p>a</p>"));
        let second = cleaned.as_slice().unwrap()[1].as_object().unwrap();
        assert_eq!(second.get("body").and_then(Value::as_str), Some("<p>b</p>"));
    }

    /// `html_field_history_get_content_at_revision` applies the patches of
    /// the revisions newer than or equal to `revision_id`.
    #[tokio::test]
    async fn test_get_content_at_revision() {
        let recs = history_env(true).await;
        let rec = recs.browse(Id::Db(1));
        // body = <div><p>b</p></div>; the patches replay the edits backwards
        rec.update_cache(
            vals! {
                "body": "<div><p>b</p></div>",
                "html_field_history": v!({
                    "body": v!([
                        v!({"patch": "+@1:<div><p>b</p>", "revision_id": 2, "create_uid": 2}),
                        v!({"patch": "+@1:<div><p>a</p>", "revision_id": 1, "create_uid": 2}),
                    ]),
                }),
            },
            false,
        )
        .await
        .unwrap();

        let ret = rec
            .call(
                "html_field_history_get_content_at_revision",
                &[v!("body"), v!(2)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(content) = ret else { panic!("expected a value") };
        let expected = apply_patch("<div><p>b</p></div>", "+@1:<div><p>b</p>").unwrap();
        assert_eq!(content.as_str(), Some(expected.as_str()));

        // revision_id 1 applies both patches
        let ret = rec
            .call(
                "html_field_history_get_content_at_revision",
                &[v!("body"), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(content) = ret else { panic!("expected a value") };
        let stepped = apply_patch(&expected, "+@1:<div><p>a</p>").unwrap();
        assert_eq!(content.as_str(), Some(stepped.as_str()));
    }

    /// `html_field_history_get_comparison_at_revision` compares the restored
    /// content with the current one.
    #[tokio::test]
    async fn test_get_comparison_at_revision() {
        let recs = history_env(true).await;
        let rec = recs.browse(Id::Db(1));
        rec.update_cache(
            vals! {
                "body": "<div><p>b</p></div>",
                "html_field_history": v!({
                    "body": v!([v!({"patch": "+@1:<div><p>a</p>", "revision_id": 1, "create_uid": 2})]),
                }),
            },
            false,
        )
        .await
        .unwrap();
        let ret = rec
            .call(
                "html_field_history_get_comparison_at_revision",
                &[v!("body"), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(comparison) = ret else { panic!("expected a value") };
        let restored = apply_patch("<div><p>b</p></div>", "+@1:<div><p>a</p>").unwrap();
        let expected = generate_comparison(&restored, "<div><p>b</p></div>").unwrap();
        assert_eq!(comparison.as_str(), Some(expected.as_str()));
    }

    /// A missing history is the Python `TypeError: 'NoneType' object is not
    /// subscriptable`; a missing field is the `KeyError`.
    #[tokio::test]
    async fn test_get_content_errors() {
        let recs = history_env(true).await;
        let rec = recs.browse(Id::Db(1));
        rec.update_cache(
            vals! {"body": "<p>a</p>", "html_field_history": null},
            false,
        )
        .await
        .unwrap();
        let error = rec
            .call(
                "html_field_history_get_content_at_revision",
                &[v!("body"), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("not subscriptable"), "{error}");

        let rec2 = recs.browse(Id::Db(2));
        rec2
            .update_cache(
                vals! {"body": "<p>a</p>", "html_field_history": v!({"other": v!([])})},
                false,
            )
            .await
            .unwrap();
        let error = rec2
            .call(
                "html_field_history_get_content_at_revision",
                &[v!("body"), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap_err();
        assert!(error.to_string().contains("KeyError"), "{error}");
    }

    /// The write check of the versioned fields: a `sanitize=False` html field
    /// fails `fields_data[f].sanitize` (the ValidationError of
    /// html_field_history_mixin.py:72 is built from this check, after the
    /// `super().write` that a null cursor cannot serve — the end-to-end write
    /// needs PostgreSQL).
    #[tokio::test]
    async fn test_field_is_sanitize() {
        let recs = history_env(false).await;
        let class = recs.class().clone();
        assert!(!field_is_sanitize(&class, "body").unwrap(), "sanitize=False");
        // a field missing from the model is the Python KeyError
        let error = field_is_sanitize(&class, "nope").unwrap_err();
        assert!(error.to_string().contains("KeyError"), "{error}");

        // a field that is not an html field has no 'sanitize' attribute
        let recs = history_env(true).await;
        let class = recs.class().clone();
        assert!(field_is_sanitize(&class, "body").unwrap(), "sanitize default");
        let mut extra = (*class).clone();
        extra.fields.insert(
            "plain".to_string(),
            FieldDef::char("plain"),
        );
        let error = field_is_sanitize(&extra, "plain").unwrap_err();
        assert!(error.to_string().contains("AttributeError"), "{error}");
    }

    /// `py_isoformat` shapes the Python `datetime.isoformat()` output.
    #[test]
    fn test_isoformat() {
        let dt =
            chrono::NaiveDateTime::parse_from_str("2024-01-02 03:04:05", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(py_isoformat(&dt), "2024-01-02T03:04:05");
        let dt = chrono::NaiveDateTime::parse_from_str(
            "2024-01-02 03:04:05.500000",
            "%Y-%m-%d %H:%M:%S%.f",
        )
        .unwrap();
        assert_eq!(py_isoformat(&dt), "2024-01-02T03:04:05.500000");
    }

    /// The Python `str()` of a set of field names (the ValidationError text).
    #[test]
    fn test_python_set_repr() {
        assert_eq!(python_set_repr(&["body".to_string()]), "{'body'}");
        assert_eq!(
            python_set_repr(&["body".to_string(), "other".to_string()]),
            "{'body', 'other'}"
        );
    }
}
