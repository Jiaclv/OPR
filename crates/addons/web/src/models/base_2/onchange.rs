//! Port of the onchange part of `odoo/addons/web/models/models.py` (unit
//! web-base-2, Python lines 2240-2486): `onchange_batch`, `onchange` and
//! `web_override_translations`.
//!
//! `onchange` overrides the `NotImplementedError` of the ORM; it drives the
//! onchange methods through `Records::apply_onchange_methods` (unit
//! orm-access) and `RecordSnapshot` (see [`super::snapshot`]). The warning
//! entries of the result are `[title, message, type]` triples, as collected
//! by `apply_onchange_methods` under the `'warnings'` key.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields::{FieldArgs, TranslateSpec, field_key};
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::shared;
use super::shared::call_value;
use super::snapshot::RecordSnapshot;

// ---------------------------------------------------------------------------
// onchange_batch (models.py:2240).
// ---------------------------------------------------------------------------

method! {
    /// `onchange_batch(values_list, field_names, fields_spec)`
    /// (models.py:2240): apply onchange to a batch of new records; only
    /// supports new records, so ``self`` must be empty (the registered
    /// method).
    pub(crate) async fn onchange_batch(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_list: Vec<Value> = p.get("values_list", Vec::new())?;
        let field_names: Vec<String> = p.get("field_names", Vec::new())?;
        let fields_spec = shared::as_object(p.get("fields_spec", v!({}))?);
        p.done()?;
        // Python: assert not self, "self must be empty"
        if !recs.is_empty() {
            return Err(OdooError::internal("self must be empty"));
        }
        let mut results: Vec<Value> = Vec::with_capacity(values_list.len());
        for values in &values_list {
            let values = values.as_object().cloned().unwrap_or_default();
            let result = onchange_impl(recs, &values, &field_names, &fields_spec).await?;
            results.push(Value::Object(result));
        }
        Ok(Ret::Value(Value::from_vec(results)))
    }
}

// ---------------------------------------------------------------------------
// onchange (models.py:2252).
// ---------------------------------------------------------------------------

method! {
    /// `onchange(values, field_names, fields_spec)` (models.py:2252):
    /// perform an onchange on the given fields, and return the result (the
    /// registered method; it overrides the `NotImplementedError` of the
    /// ORM).
    pub(crate) async fn onchange(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values = shared::as_object(p.get("values", v!({}))?);
        let field_names: Vec<String> = p.get("field_names", Vec::new())?;
        let fields_spec = shared::as_object(p.get("fields_spec", v!({}))?);
        p.done()?;
        let result = onchange_impl(recs, &values, &field_names, &fields_spec).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The body of `onchange`.
async fn onchange_impl(
    recs: &Records,
    values: &Object,
    field_names: &[String],
    fields_spec: &Object,
) -> OdooResult<Object> {
    // this is for tests using `Form`
    recs.env().flush_all().await?;

    let env = recs.env().clone();
    let registry = env.registry().clone();
    let first_call = field_names.is_empty();

    recs.check_access(if recs.is_empty() { "create" } else { "write" }).await?;

    if field_names.iter().any(|fname| recs.class().field(fname).is_none()) {
        return Ok(Object::new());
    }

    let mut values = values.clone();
    let mut field_names = field_names.to_vec();

    if first_call {
        // field_names = [fname for fname in values if fname != 'id']
        field_names = values
            .keys()
            .filter(|fname| fname != &"id")
            .cloned()
            .collect();
        let missing_names: Vec<String> = fields_spec
            .keys()
            .filter(|fname| !values.contains_key(fname.as_str()))
            .cloned()
            .collect();
        let missing: Vec<&str> = missing_names.iter().map(String::as_str).collect();
        let defaults = recs.default_get(&missing).await?;
        for field_name in &missing_names {
            if let Some(default) = defaults.get(field_name) {
                values.insert(field_name.clone(), default.clone());
                field_names.push(field_name.clone());
            } else {
                let field = recs.class().get_field(field_name)?;
                let depends = registry
                    .field_depends
                    .get(&field_key(&field.model_name, &field.name))
                    .map(Vec::is_empty)
                    .unwrap_or(true);
                if field.compute.is_none() || !depends {
                    // don't assign computed fields without dependencies,
                    // otherwise they don't get computed
                    values.insert(field_name.clone(), Value::Bool(false));
                }
            }
        }
    }

    // prefetch x2many lines: this speeds up the initial snapshot by avoiding
    // computing fields on new records as much as possible, as that can be
    // costly and is not necessary at all
    let spec_names: Vec<&str> = fields_spec.keys().map(String::as_str).collect();
    recs.fetch(Some(&spec_names)).await?;
    for (field_name, field_spec) in fields_spec {
        let field = recs.class().get_field(field_name)?;
        if field.ty != odoo_orm::fields::FieldType::One2many
            && field.ty != odoo_orm::fields::FieldType::Many2many
        {
            continue;
        }
        let sub_fields_spec = field_spec.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
        if !sub_fields_spec.is_empty() && values.get(field_name).map(Value::is_truthy).unwrap_or(false) {
            // retrieve all line ids in commands
            let lines_field = recs.recs(field_name).await?;
            let mut line_ids: Vec<Id> = lines_field.ids().to_vec();
            for cmd in values.get(field_name).and_then(Value::as_slice).unwrap_or(&[]) {
                let code = cmd.idx(0).and_then(Value::as_i64);
                if code == Some(odoo::value::Command::Update.code())
                    || code == Some(odoo::value::Command::Link.code())
                {
                    if let Some(id) = cmd.idx(1) {
                        line_ids.push(Id::from_value(id)?);
                    }
                } else if code == Some(odoo::value::Command::Set.code()) {
                    for id in cmd.idx(2).and_then(Value::as_slice).unwrap_or(&[]) {
                        line_ids.push(Id::from_value(id)?);
                    }
                }
            }
            // keep the first occurrence of each id (Python: an OrderedSet)
            let mut seen = HashSet::new();
            line_ids.retain(|id| seen.insert(id.clone()));

            // prefetch stored fields on lines
            let lines = lines_field.browse(line_ids.clone());
            let sub_names: Vec<&str> = sub_fields_spec.keys().map(String::as_str).collect();
            lines.fetch(Some(&sub_names)).await?;
            // copy the cache of lines to their corresponding new records;
            // this avoids computing computed stored fields on new_lines
            let new_ids: Vec<Id> = line_ids
                .iter()
                .map(|id| match id {
                    Id::Db(db) => Id::New(NewId::with_origin(*db)),
                    // Python would wrap the new id into another NewId; the
                    // port keeps it (the identity is what matters)
                    id => id.clone(),
                })
                .collect();
            let new_lines = lines.browse(new_ids);
            for sub_name in sub_fields_spec.keys() {
                let field = lines.class().get_field(sub_name)?.clone();
                for (new_line, line) in new_lines.iter().zip(lines.iter()) {
                    let line_value = field
                        .convert_to_cache(&line.get(sub_name).await?, &new_line, false)
                        .await?;
                    // field._update_cache(new_line, line_value): write the
                    // cache directly, without validation
                    new_line.env().cache().set(&new_line, &field, line_value, false).await?;
                }
            }
        }
    }

    // Isolate changed values, to handle inconsistent data sent from the
    // client side: when a form view contains two one2many fields that
    // overlap, the lines that appear in both fields may be sent with
    // different data. The idea is to put the other fields in cache first, so
    // that the snapshot contains their value, then update it with the
    // changed values.
    let mut initial_values = values.clone();
    let mut changed_values = Object::new();
    for field_name in &field_names {
        let value = initial_values
            .shift_remove(field_name)
            .ok_or_else(|| OdooError::internal(format!("onchange: field {field_name:?} is not in values")))?;
        changed_values.insert(field_name.clone(), value);
    }

    // do not force delegate fields to False
    for parent_name in recs.class().inherits().values() {
        if !initial_values.get(parent_name).map(Value::is_truthy).unwrap_or(true) {
            initial_values.shift_remove(parent_name);
        }
    }

    // create a new record with initial values
    let record = if !recs.is_empty() {
        // fill in the cache of record with the values of self, then apply
        // initial values on top of the values of self
        let mut cache_values = Object::new();
        for field_name in fields_spec.keys() {
            cache_values.insert(field_name.clone(), recs.get(field_name).await?);
        }
        let record = recs.new_record(cache_values, Some(recs), None).await?;
        record.update_cache(initial_values.clone(), true).await?;
        record
    } else {
        // set changed values to null in initial_values; not setting them
        // triggers default_get() on the new record when creating snapshot0
        for field_name in &field_names {
            initial_values.insert(field_name.clone(), Value::Bool(false));
        }
        recs.new_record(initial_values.clone(), None, None).await?
    };

    // make parent records match with the form values; this ensures that
    // computed fields on parent records have all their dependencies at
    // their expected value
    for field_name in initial_values.keys() {
        let Some(field) = recs.class().field(field_name) else {
            continue;
        };
        if field.inherited {
            let related = field.related.clone().unwrap_or_default();
            let parent_name = related.split('.').next().unwrap_or_default().to_string();
            let sub_field_name = related.split_once('.').map(|(_, rest)| rest.to_string()).unwrap_or_default();
            let parent = record.recs(&parent_name).await?;
            if !parent.is_empty() {
                let mut parent_values = Object::new();
                parent_values.insert(sub_field_name, record.get(field_name).await?);
                parent.update_cache(parent_values, true).await?;
            }
        }
    }

    // make a snapshot based on the initial values of record
    let mut snapshot0 = RecordSnapshot::new(record.clone(), fields_spec.clone(), !first_call).await?;

    // store changed values in cache; also trigger recomputations based on
    // subfields (e.g., line.a has been modified, line.b is computed stored
    // and depends on line.a, but line.b is not in the form view)
    record.update_cache(changed_values.clone(), true).await?;

    // update snapshot0 with changed values
    for field_name in &field_names {
        snapshot0.fetch(field_name).await?;
    }

    // Determine which field(s) should be triggered an onchange. On the first
    // call, 'names' only contains fields with a default.
    let mut todo_names: Vec<String> = if first_call {
        let mut names: Vec<String> = field_names.clone();
        names.extend(fields_spec.keys().cloned());
        // unique(itertools.chain(field_names, fields_spec))
        let mut seen = HashSet::new();
        names.retain(|name| seen.insert(name.clone()));
        names
    } else {
        field_names.clone()
    };
    let mut done: HashSet<String> = HashSet::new();

    // mark fields to do as modified to trigger recomputations
    let mut protected: Vec<odoo_orm::fields::FieldDef> = Vec::new();
    let field_computed = registry.field_computed()?;
    for field_name in &field_names {
        let field = recs.class().get_field(field_name)?.clone();
        let key = field_key(&field.model_name, &field.name);
        match field_computed.get(&key) {
            Some(group) if !group.is_empty() => {
                for group_key in group {
                    let group_class = registry.get_model(&group_key.0)?;
                    if let Some(group_field) = group_class.field(&group_key.1) {
                        protected.push(group_field.clone());
                    }
                }
            }
            _ => protected.push(field),
        }
    }

    env.protecting(vec![(protected, record.clone())], {
        let record = record.clone();
        let todo_names = todo_names.clone();
        let recs = recs.clone();
        move || async move {
            if first_call {
                let all_names: Vec<&str> = recs.class().fields.keys().map(String::as_str).collect();
                record.modified(&all_names, false, false).await?;
            } else {
                let names: Vec<&str> = todo_names.iter().map(String::as_str).collect();
                record.modified(&names, false, false).await?;
            }
            for field_name in &todo_names {
                let field = recs.class().get_field(field_name)?;
                if field.inherited {
                    // modifying an inherited field should modify the parent
                    // record accordingly; because we don't actually assign
                    // the modified field on the record, the modification on
                    // the parent record has to be done explicitly
                    let related = field.related.clone().unwrap_or_default();
                    let parent_name = related.split('.').next().unwrap_or_default().to_string();
                    let parent = record.recs(&parent_name).await?;
                    if !parent.is_empty() {
                        let value = record.get(field_name).await?;
                        parent.set(field_name, value).await?;
                    }
                }
            }
            Ok(())
        }
    })
    .await?;

    let mut result = Object::new();
    result.insert("warnings".to_string(), v!([]));

    // process names in order
    while !todo_names.is_empty() {
        // apply field-specific onchange methods
        let mut visited_onchanges: Vec<&'static str> = Vec::new();
        for field_name in &todo_names {
            record.apply_onchange_methods(field_name, &mut result, &visited_onchanges).await?;
            if let Some(methods) = recs.class().onchange_methods.get(field_name) {
                for method_name in methods {
                    if !visited_onchanges.contains(method_name) {
                        visited_onchanges.push(method_name);
                    }
                }
            }
            done.insert(field_name.clone());
        }

        if !env.context().get("recursive_onchanges").map(Value::is_truthy).unwrap_or(true) {
            break;
        }

        // determine which fields to process for the next pass
        let mut next_pass: Vec<String> = Vec::new();
        for field_name in fields_spec.keys() {
            if !done.contains(field_name) && snapshot0.has_changed(field_name).await? {
                next_pass.push(field_name.clone());
            }
        }
        todo_names = next_pass;
    }

    // make the snapshot with the final values of record
    let snapshot1 = RecordSnapshot::new(record.clone(), fields_spec.clone(), true).await?;

    // determine values that have changed by comparing snapshots
    let value = snapshot1.diff(Some(&snapshot0), first_call).await?;
    result.insert("value".to_string(), Value::Object(value));

    // format warnings
    let warnings = result.shift_remove("warnings").unwrap_or(v!([]));
    let warnings: Vec<Value> = warnings.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
    // deduplicate, like the OrderedSet the onchange methods add to
    let mut unique_warnings: Vec<Value> = Vec::new();
    for warning in warnings {
        if !unique_warnings.iter().any(|seen| seen.py_eq(&warning)) {
            unique_warnings.push(warning);
        }
    }
    if unique_warnings.len() == 1 {
        let warning = &unique_warnings[0];
        let title = warning.idx(0).cloned().unwrap_or(Value::Null);
        let message = warning.idx(1).cloned().unwrap_or(Value::Null);
        let mut type_ = warning.idx(2).cloned().unwrap_or(Value::Null);
        if !type_.is_truthy() {
            type_ = Value::from("dialog");
        }
        let mut formatted = Object::new();
        formatted.insert("title".to_string(), title);
        formatted.insert("message".to_string(), message);
        formatted.insert("type".to_string(), type_);
        result.insert("warning".to_string(), Value::Object(formatted));
    } else if unique_warnings.len() > 1 {
        // concatenate warning titles and messages
        let message = unique_warnings
            .iter()
            .filter_map(|warning| {
                let title = warning.idx(0).and_then(Value::as_str).unwrap_or_default();
                let message = warning.idx(1).and_then(Value::as_str).unwrap_or_default();
                Some(format!("{title}\n\n{message}"))
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        let mut formatted = Object::new();
        formatted.insert("title".to_string(), Value::from("Warnings"));
        formatted.insert("message".to_string(), Value::from(message));
        formatted.insert("type".to_string(), Value::from("dialog"));
        result.insert("warning".to_string(), Value::Object(formatted));
    }

    Ok(result)
}

// ---------------------------------------------------------------------------
// web_override_translations (models.py:2471).
// ---------------------------------------------------------------------------

method! {
    /// `web_override_translations(values)` (models.py:2471): override all
    /// the modal translations of the given fields with the provided value
    /// for each field (the registered method).
    pub(crate) async fn web_override_translations(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values = shared::as_object(p.get("values", v!({}))?);
        p.done()?;
        web_override_translations_impl(recs, &values).await?;
        Ok(Ret::None)
    }
}

/// Whether the field has `translate=True` (Python `field.translate is
/// True`).
fn translate_is_true(field: &odoo_orm::fields::FieldDef) -> bool {
    match &field.args {
        FieldArgs::Char { translate: Some(TranslateSpec::Bool(true)), .. }
        | FieldArgs::Text { translate: Some(TranslateSpec::Bool(true)), .. }
        | FieldArgs::Html { translate: Some(TranslateSpec::Bool(true)), .. } => true,
        _ => false,
    }
}

/// The body of `web_override_translations`.
async fn web_override_translations_impl(recs: &Records, values: &Object) -> OdooResult<()> {
    recs.ensure_one()?;
    for (field_name, new_value) in values {
        let field = recs.class().get_field(field_name)?;
        if translate_is_true(field) {
            // translations = {lang: False for lang, _ in
            //     self.env['res.lang'].get_installed()}
            let installed = call_value(&recs.model("res.lang"), "get_installed", &[], &Object::new()).await?;
            let mut translations = Object::new();
            if let Value::Array(pairs) = &installed {
                for pair in pairs {
                    if let Some(lang) = pair.idx(0).and_then(Value::as_str) {
                        translations.insert(lang.to_string(), Value::Bool(false));
                    }
                }
            }
            translations.insert("en_US".to_string(), new_value.clone());
            let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
            translations.insert(lang, new_value.clone());
            recs.update_field_translations(field_name, translations, "").await?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "onchange/tests.rs"]
mod tests;
