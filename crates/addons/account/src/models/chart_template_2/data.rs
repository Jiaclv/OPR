//! Port of the template data gathering of `AccountChartTemplate`
//! (`odoo/addons/account/models/chart_template.py` lines 849-892) and the
//! xmlid tooling (1272-1282): `_get_chart_template_model_data`,
//! `_get_chart_template_data`, `company_xmlid` and `ref`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::template_register::{self, TemplateFunc};
use super::{into_value, rec_ids_value, ret_object};

// ---------------------------------------------------------------------------
// `_get_chart_template_model_data` (chart_template.py:849).
// ---------------------------------------------------------------------------

method! {
    /// `_get_chart_template_model_data(self, template_code, model, demo=False)`
    /// (chart_template.py:849): lightweight version of
    /// `_get_chart_template_data` targeting only one model.
    pub async fn _get_chart_template_model_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        let model: String = p.get("model", String::new())?;
        let demo: bool = p.get("demo", false)?;
        p.done()?;
        let register = template_register::template_register();
        let mut model_data = Object::new();
        for code in parent_codes(recs, &template_code).await? {
            for func in template_register::functions_for(&register, demo, code.as_deref(), &model) {
                if let Some(data) = func.call(recs, &template_code).await? {
                    // `model_data[xmlid].update(values)`
                    for (xmlid, values) in &data {
                        let Some(values) = values.as_object() else {
                            continue;
                        };
                        let records = object_records_mut(&mut model_data, xmlid);
                        for (fname, value) in values {
                            records.insert(fname.clone(), value.clone());
                        }
                    }
                }
            }
        }
        Ok(Ret::Value(Value::Object(model_data)))
    }
}

// ---------------------------------------------------------------------------
// `_get_chart_template_data` (chart_template.py:860).
// ---------------------------------------------------------------------------

method! {
    /// `_get_chart_template_data(self, template_code, demo=False, module=None)`
    /// (chart_template.py:860): gather the data of every template function.
    ///
    /// The returned value is `{model: {xml_id: values}}`; the `template_data`
    /// section is a flat dict under its own key. The Python defaultdict keeps
    /// `'res.company'` first (the key is touched up front); the port inserts
    /// it at the beginning too.
    pub async fn _get_chart_template_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        let demo: bool = p.get("demo", false)?;
        let module: Option<String> = p.opt("module")?;
        p.done()?;

        let mut template_data = Object::new();
        // `template_data['res.company']` — ensure it's the first property
        // when iterating
        template_data.insert("res.company".into(), Value::object());
        let translatable_model_fields = ret_object(
            recs.call("_get_translatable_template_model_fields", &[], &Object::new()).await?,
            "_get_translatable_template_model_fields",
        )?;
        let untranslatable_model_fields = ret_object(
            recs.call("_get_untranslatable_fields_to_translate", &[], &Object::new()).await?,
            "_get_untranslatable_fields_to_translate",
        )?;
        let register = template_register::template_register();
        for code in parent_codes(recs, &template_code).await? {
            // the functions of one template code, grouped per model and
            // sorted by TEMPLATE_MODELS index (1000 for the others), like the
            // Python `sorted(self._template_register[demo][code].items(), key=...)`
            let mut by_model: Vec<(&'static str, Vec<&TemplateFunc>)> = Vec::new();
            for func in &register {
                if !func.matches(demo, code.as_deref()) {
                    continue;
                }
                match by_model.iter_mut().find(|(model, _)| *model == func.model) {
                    Some((_, funcs)) => funcs.push(func),
                    None => by_model.push((func.model, vec![func])),
                }
            }
            by_model.sort_by_key(|(model, _)| {
                super::TEMPLATE_MODELS.iter().position(|name| name == model).unwrap_or(1000)
            });
            for (model, funcs) in by_model {
                let translatable_fields = template_fields_of(&translatable_model_fields, model);
                let untranslatable_fields = template_fields_of(&untranslatable_model_fields, model);
                for func in funcs {
                    // `if module is not None and func._module != module`
                    if let Some(module) = &module {
                        if func.module != module.as_str() {
                            continue;
                        }
                    }
                    let Some(data) = func.call(recs, &template_code).await? else {
                        continue;
                    };
                    if model == "template_data" {
                        // the flat dict of the `template_data` section
                        let section = object_records_mut(&mut template_data, "template_data");
                        for (fname, value) in &data {
                            section.insert(fname.clone(), value.clone());
                        }
                        continue;
                    }
                    for (xmlid, record) in &data {
                        let Some(record) = record.as_object() else {
                            continue;
                        };
                        // Store information about which module each field value
                        // originates from (for code translations). The final
                        // value of different fields may be determined by
                        // different functions. The last function to modify the
                        // record may not modify all or any of the translatable
                        // fields.
                        let mut record = record.clone();
                        let mut modules = match record.get("__translation_module__") {
                            Some(Value::Object(existing)) => existing.clone(),
                            _ => Object::new(),
                        };
                        for field in translatable_fields.iter().chain(untranslatable_fields.iter()) {
                            if record.contains_key(field) {
                                modules.insert(field.clone(), Value::from(func.module));
                            }
                        }
                        record.insert("__translation_module__".into(), Value::Object(modules));
                        // `template_data[model][xmlid].update(record)`
                        let records = object_records_mut(&mut template_data, model);
                        let existing = match records.get_mut(xmlid) {
                            Some(Value::Object(existing)) => existing,
                            _ => {
                                records.insert(xmlid.clone(), Value::object());
                                match records.get_mut(xmlid) {
                                    Some(Value::Object(existing)) => existing,
                                    _ => unreachable!("just inserted an object"),
                                }
                            }
                        };
                        for (fname, value) in &record {
                            existing.insert(fname.clone(), value.clone());
                        }
                    }
                }
            }
        }
        // `template_data['account.move'] = template_data.pop('account.move')`
        // — moves the section to the end, like the Python dict reassignment
        super::object_move_to_end(&mut template_data, "account.move");
        // `if not template_data['res.company']: del template_data['res.company']`
        if template_data
            .get("res.company")
            .and_then(Value::as_object)
            .map(Object::is_empty)
            .unwrap_or(false)
        {
            template_data.shift_remove("res.company");
        }
        Ok(Ret::Value(Value::Object(template_data)))
    }
}

// ---------------------------------------------------------------------------
// `company_xmlid` / `ref` (chart_template.py:1272-1282).
// ---------------------------------------------------------------------------

method! {
    /// `company_xmlid(self, xmlid, company=None)` (chart_template.py:1272):
    /// the company-prefixed xml_id of a bare template name.
    pub async fn company_xmlid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlid: String = p.get("xmlid", String::new())?;
        let company_value: Option<Value> = p.opt("company")?;
        p.done()?;
        // `if '.' in xmlid: return xmlid`
        if xmlid.contains('.') {
            return Ok(Ret::Value(Value::from(xmlid)));
        }
        // `company = company or self.env.company`
        let company = match company_value {
            Some(value) if value.is_truthy() => recs_of_company(&value, recs),
            _ => recs.env().company().await?,
        };
        // `f"account.{company.id}_{xmlid}"` — an empty recordset gives the
        // `False` id, like `record.id` in Python
        let company_id = if company.is_empty() {
            Value::Bool(false)
        } else {
            Value::Int(company.int_ids()?.first().copied().unwrap_or_default())
        };
        Ok(Ret::Value(Value::from(format!("account.{}_{}", company_id.py_repr(), xmlid))))
    }
}

method! {
    /// `ref(self, xmlid, raise_if_not_found=True)` (chart_template.py:1278):
    /// the record of a template xml_id, with the root-company fallback.
    pub async fn ref_(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlid: String = p.get("xmlid", String::new())?;
        let raise_if_not_found: bool = p.get("raise_if_not_found", true)?;
        p.done()?;
        let company_xmlid = into_value(
            recs.call("company_xmlid", &[Value::from(xmlid.as_str())], &Object::new()).await?,
        );
        let Some(company_xmlid) = company_xmlid.as_str() else {
            return Err(OdooError::internal("company_xmlid did not return a string"));
        };
        // `self.env.ref(company_xmlid, raise_if_not_found=False)`
        if let Some(record) = recs.env().ref_(company_xmlid, false).await? {
            return Ok(Ret::Records(record));
        }
        // `... or self.env.ref(company_xmlid of the root company,
        // raise_if_not_found)`
        let root_company = recs.env().company().await?.recs("root_id").await?;
        let root_kwargs = vals! {"company": rec_ids_value(&root_company)?};
        let root_xmlid =
            into_value(recs.call("company_xmlid", &[Value::from(xmlid.as_str())], &root_kwargs).await?);
        let Some(root_xmlid) = root_xmlid.as_str() else {
            return Err(OdooError::internal("company_xmlid did not return a string"));
        };
        match recs.env().ref_(root_xmlid, raise_if_not_found).await? {
            Some(record) => Ok(Ret::Records(record)),
            // the falsy `False` env.ref gives when the record is not found
            None => Ok(Ret::Records(recs.env().model("ir.model.data").browse(()))),
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// `d[k] = d.get(k) or {}` as a mutable `Object` view: the values dict of a
/// template data key, created when missing.
pub(crate) fn object_records_mut<'a>(data: &'a mut Object, key: &str) -> &'a mut Object {
    let entry = data.entry(key.to_string()).or_insert_with(Value::object);
    if !matches!(entry, Value::Object(_)) {
        *entry = Value::object();
    }
    match entry {
        Value::Object(records) => records,
        _ => unreachable!("just reset to an object"),
    }
}

/// `[None] + self._get_parent_template(template_code)`: the template code and
/// its parents, the generic code `None` first.
async fn parent_codes(recs: &Records, template_code: &str) -> OdooResult<Vec<Option<String>>> {
    let mut codes = vec![None];
    let parents = match recs.call("_get_parent_template", &[Value::from(template_code)], &Object::new()).await? {
        Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
        _ => return Err(OdooError::internal("_get_parent_template did not return a list")),
    };
    codes.extend(parents.into_iter().map(|value| value.as_str().map(str::to_string)));
    Ok(codes)
}

/// The field names of one model, from the
/// `_get_translatable_template_model_fields` / `_get_untranslatable_fields_to_translate`
/// result (a missing model gives no field, like `dict.get(model, [])`).
pub(crate) fn template_fields_of(model_fields: &Object, model: &str) -> Vec<String> {
    model_fields
        .get(model)
        .and_then(Value::as_slice)
        .map(|fields| {
            fields
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The `res.company` recordset a company value stands for.
fn recs_of_company(value: &Value, recs: &Records) -> Records {
    let ids: Vec<Id> = match value {
        Value::Int(id) => vec![Id::Db(*id)],
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                items.iter().filter_map(|v| v.as_i64().map(Id::Db)).collect()
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    };
    recs.env().model("res.company").browse(ids)
}
