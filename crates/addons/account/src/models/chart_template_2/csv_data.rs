//! Port of the CSV parsing and the tax tag dereferencing of
//! `AccountChartTemplate` (`odoo/addons/account/models/chart_template.py`
//! lines 1292-1403): `_get_tag_mapper`, `_deref_account_tags` and
//! `_parse_csv`.
//!
//! The Python `_get_tag_mapper` returns the mapping closure
//! (`mapping_getter`); a function object cannot travel through the dynamic
//! calling convention, so the port inlines the closure as the
//! [`mapping_getter`] helper `_deref_account_tags` uses — see the status
//! file.

use std::collections::HashSet;
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{command_parts, into_value, is_command_code, ret_object, TAX_TAG_DELIMITER};

// ---------------------------------------------------------------------------
// `_parse_csv` (chart_template.py:1351).
// ---------------------------------------------------------------------------

/// The body of `_parse_csv` (chart_template.py:1351): read the CSV files of
/// one model of the template (`data/template/<model>[-<template>].csv`, the
/// parent templates first) into `{xml_id: values}`.
///
/// The rows are read like `csv.DictReader` does: the first record is the
/// header, the columns are matched to it positionally, a missing cell reads
/// as the falsy `None`, and the file encoding is UTF-8 (a `csv::Error` where
/// Python would raise `csv.Error` / `UnicodeDecodeError`).
pub(super) async fn parse_csv_body(
    recs: &Records,
    template_code: &str,
    model: &str,
    module: Option<&str>,
) -> OdooResult<Object> {
    let model_recs = recs.env().try_model(model)?;
    // `if module is None: module = self._get_chart_template_mapping()
    //  .get(template_code)['module']` — a missing code or module is the
    // `KeyError` of the Python source
    let module = match module {
        Some(module) => module.to_string(),
        None => {
            let mapping = ret_object(
                recs.call("_get_chart_template_mapping", &[], &Object::new()).await?,
                "_get_chart_template_mapping",
            )?;
            let template = super::require_key(&mapping, template_code)?;
            let template = template
                .as_object()
                .ok_or_else(|| OdooError::internal("the template data is not a dict"))?;
            super::require_key(template, "module")?.to_string()
        }
    };
    // `assert re.fullmatch(r"[a-z0-9_]+", module)`
    static MODULE_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^[a-z0-9_]+$").expect("the module name regex"));
    if !MODULE_RE.is_match(&module) {
        return Err(OdooError::internal(format!(
            "AssertionError: the module name {module:?} does not match [a-z0-9_]+"
        )));
    }

    // `for template in self._get_parent_template(template_code)[::-1] or ['']:`
    let parents: Vec<String> =
        match recs.call("_get_parent_template", &[v!(template_code)], &Object::new()).await? {
            Ret::Value(value) => value
                .as_slice()
                .map(|items| {
                    items.iter().filter_map(|code| code.as_str().map(str::to_string)).collect()
                })
                .unwrap_or_default(),
            _ => return Err(OdooError::internal("_get_parent_template did not return a list")),
        };
    let templates: Vec<String> =
        if parents.is_empty() { vec![String::new()] } else { parents.into_iter().rev().collect() };

    let mut res = Object::new();
    for template in &templates {
        let suffix = if template.is_empty() { String::new() } else { format!("-{template}") };
        let path = format!("{module}/data/template/{model}{suffix}.csv");
        // `with file_open(...) as csv_file: ...` / `except FileNotFoundError:`
        // — the lookup can fail with "File not found" (no addons path has the
        // file) or the open itself with a not-found os error
        let file = match odoo_tools::misc::file_open(&path, "r", &[], &[]) {
            Ok(file) => file,
            Err(err) => {
                if is_file_not_found(&err) {
                    super::logger().debug(format!(
                        "No file {model} found for template '{module}'"
                    ));
                    continue;
                }
                return Err(err);
            }
        };
        let reader = csv::ReaderBuilder::new().flexible(true).from_reader(file);
        parse_csv_reader(recs, reader, &model_recs, &mut res).await?;
    }
    Ok(res)
}

/// The per-file part of `_parse_csv` (chart_template.py:1377-1399): the
/// `csv.DictReader` loop over one template file, updating ``res``.
async fn parse_csv_reader<R: std::io::Read>(
    recs: &Records,
    mut reader: csv::Reader<R>,
    model_recs: &Records,
    res: &mut Object,
) -> OdooResult<()> {
    let headers = reader
        .headers()
        .map_err(|err| OdooError::internal(format!("csv error: {err}")))?
        .clone();
    let id_position = headers.iter().position(|header| header == "id");
    for result in reader.records() {
        let record =
            result.map_err(|err| OdooError::internal(format!("csv error: {err}")))?;
        // `if row['id']:` — a header without an `id` column is the `KeyError`
        // of the Python source, raised on the first data row
        let Some(id_position) = id_position else {
            return Err(OdooError::internal("KeyError: 'id'"));
        };
        let Some(row_id) = record.get(id_position).filter(|id| !id.is_empty()) else {
            continue;
        };

        // `res[row['id']].update({key.split('/')[0]: evaluate(...) for ...})`
        let entry = super::data::object_records_mut(res, row_id);
        for (index, key) in headers.iter().enumerate() {
            if key == "id" {
                continue;
            }
            let Some(value) = record.get(index).filter(|value| !value.is_empty()) else {
                continue;
            };
            // `if key != 'id' and value and ('@' in key or key in model_fields)`
            if !key.contains('@') && !model_recs.class().fields.contains_key(key) {
                continue;
            }
            let evaluated = evaluate(key, value, model_recs)?;
            entry.insert(key.split('/').next().unwrap_or(key).to_string(), evaluated);
        }

        // the `/`-path commands: `create_added` is reset on every row
        let mut create_added: HashSet<String> = HashSet::new();
        for (index, key) in headers.iter().enumerate() {
            let Some(value) = record.get(index).filter(|value| !value.is_empty()) else {
                continue;
            };
            if !key.contains('/') {
                continue;
            }
            // `*model_path, fname = key.split('/')`
            let Some((model_path, fname)) = key.rsplit_once('/') else {
                continue;
            };
            let model_path: Vec<&str> = model_path.split('/').collect();
            let path_str = model_path.join("/");
            // `CurrentModel = Model; sub = res[last_id]`
            let mut current_model = model_recs.clone();
            let mut sub = super::data::object_records_mut(res, row_id);
            for path_component in model_path {
                // `if path_str not in create_added:` — append a
                // `Command.create({})` on the first key of the row that walks
                // this path
                if !create_added.contains(&path_str) {
                    create_added.insert(path_str.clone());
                    let component = sub
                        .entry(path_component.to_string())
                        .or_insert_with(|| Value::Array(Vec::new()));
                    match component {
                        Value::Array(list) => list.push(v!([0, 0, v!({})])), // Command.create({})
                        _ => {
                            return Err(OdooError::internal(format!(
                                "AttributeError: {path_component:?} is not a list"
                            )))
                        }
                    }
                }
                // `sub = sub[path_component][-1][2]`
                let component = sub.get_mut(path_component).ok_or_else(|| {
                    OdooError::internal(format!("KeyError: {path_component:?}"))
                })?;
                let Value::Array(list) = component else {
                    return Err(OdooError::internal(format!(
                        "TypeError: {path_component:?} is not a list of commands"
                    )));
                };
                let last = list
                    .last_mut()
                    .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
                sub = command_values_mut(last)
                    .ok_or_else(|| OdooError::internal("the command has no values dict"))?;
                // `CurrentModel = self.env[CurrentModel[path_component]._name]`
                let comodel = current_model
                    .class()
                    .fields
                    .get(path_component)
                    .and_then(|field| field.comodel())
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {path_component:?}")))?;
                current_model = recs.env().try_model(comodel)?;
            }
            // `sub[fname] = evaluate(fname, value, CurrentModel._fields)`
            let evaluated = evaluate(fname, value, &current_model)?;
            sub.insert(fname.to_string(), evaluated);
        }
    }
    Ok(())
}

/// Whether the `file_open` error is the Python `FileNotFoundError` of a
/// template file that is not there: either the addons-path lookup
/// ("File not found: …") or the open itself (a not-found os error — Windows
/// `os error 2`/`os error 3`, Unix `No such file or directory`).
fn is_file_not_found(err: &OdooError) -> bool {
    let message = err.to_string();
    if message.starts_with("File not found:") {
        return true;
    }
    if message.contains("cannot open") {
        return ["os error 2", "os error 3", "No such file", "cannot find the path"]
            .iter()
            .any(|not_found| message.contains(not_found));
    }
    false
}

/// `[command, id, values][2]` — the values dict of a command triple, mutable.
fn command_values_mut(element: &mut Value) -> Option<&mut Object> {
    element
        .as_array_mut()
        .and_then(|items| items.get_mut(2))
        .and_then(Value::as_object_mut)
}

/// The `evaluate` closure of `_parse_csv` (chart_template.py:1359): coerce a
/// CSV cell to the template value — a stripped string for the `char` fields,
/// a Python literal for the `boolean`/`int`/`float` types, the raw string
/// otherwise.
fn evaluate(key: &str, value: &str, model: &Records) -> OdooResult<Value> {
    // `if not value: return value`
    if value.is_empty() {
        return Ok(Value::from(value));
    }
    // `if '@' in key: return value`
    if key.contains('@') {
        return Ok(Value::from(value));
    }
    // `if '/' in key: return []`
    if key.contains('/') {
        return Ok(Value::Array(Vec::new()));
    }
    // `if model_fields:` — the fields dict of a model is never empty
    let fields = &model.class().fields;
    if !fields.is_empty() {
        let Some(field) = fields.get(key) else {
            // the callers only pass field names of the model (the Python
            // `model_fields[key]` would raise `KeyError`)
            return Err(OdooError::internal(format!("KeyError: {key:?}")));
        };
        let field_type = field.ty.python_name();
        if matches!(field_type, "boolean" | "int" | "float") {
            return literal_eval(value);
        }
        if field_type == "char" {
            return Ok(Value::from(value.trim()));
        }
    }
    Ok(Value::from(value))
}

/// `ast.literal_eval(value)` for the scalar CSV cells: `True`/`False`, an
/// int, a float; anything else is the Python `ValueError` (leading zeros and
/// non-literal strings are accepted as numbers here, unlike
/// `ast.literal_eval` — see the status file).
fn literal_eval(value: &str) -> OdooResult<Value> {
    match value {
        "True" => return Ok(v!(true)),
        "False" => return Ok(v!(false)),
        _ => {}
    }
    if let Ok(int) = value.parse::<i64>() {
        return Ok(Value::Int(int));
    }
    if let Ok(float) = value.parse::<f64>() {
        return Ok(Value::Float(float));
    }
    Err(OdooError::internal(format!(
        "ValueError: malformed node or string: {value:?}"
    )))
}

method! {
    /// `_parse_csv(self, template_code, model, module=None)`
    /// (chart_template.py:1351).
    pub async fn _parse_csv(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        let model: String = p.get("model", String::new())?;
        let module: Option<String> = p.opt("module")?;
        p.done()?;
        let data = parse_csv_body(recs, &template_code, &model, module.as_deref()).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

// ---------------------------------------------------------------------------
// `_get_tag_mapper` / `_deref_account_tags` (chart_template.py:1292-1349).
// ---------------------------------------------------------------------------

/// The body of the `mapping_getter` closure `_get_tag_mapper` returns
/// (chart_template.py:1298): map the tag names (or xml_ids) of a repartition
/// line template to tag ids (an explicit xml_id is kept as is).
async fn mapping_getter(recs: &Records, country_id: i64, tags: &[&str]) -> OdooResult<Vec<Value>> {
    // `{x.name: x.id for x in self.env['account.account.tag']
    //    .with_context(active_test=False, lang='en_US').search([...])}`
    let tag_model = recs
        .env()
        .model("account.account.tag")
        .with_context(vals! {"active_test": false, "lang": "en_US"});
    let tags_domain = v!([v!(["applicability", "=", "taxes"]), v!(["country_id", "=", country_id])]);
    let tags_recs = tag_model.search(&tags_domain, 0, None, None).await?;
    let mut tags_by_name: Vec<(String, i64)> = Vec::new();
    for tag in tags_recs.iter() {
        let name = tag.get("name").await?.to_string();
        let id = tag.int_ids()?.first().copied().unwrap_or_default();
        tags_by_name.push((name, id));
    }

    let mut res: Vec<Value> = Vec::new();
    for tag in tags {
        // make sure that it is a xmlid and not a random tag containing a `.`
        // by checking the module name exists
        let module = module_of_xmlid(tag);
        let is_xmlid = match &module {
            Some(module) => {
                let ret = recs
                    .model("ir.module.module")
                    .call("_get", &[v!(module.as_str())], &Object::new())
                    .await?;
                into_value(ret).is_truthy()
            }
            None => false,
        };
        if is_xmlid {
            // xml_id => explicit data, doesn't need to be mapped
            res.push(Value::from(*tag));
            continue;
        }
        // `format_tag = re.sub(r'\s+', ' ', tag.strip())`
        let format_tag = tag.split_whitespace().collect::<Vec<_>>().join(" ");
        let mapped_tag = tags_by_name.iter().find(|(name, _)| *name == format_tag).map(|(_, id)| *id);
        match mapped_tag {
            Some(id) => {
                res.push(Value::Int(id));
            }
            None => {
                let country = recs.env().model("res.country").browse(vec![Id::Db(country_id)]);
                let country_name = country.get("name").await?.to_string();
                if !recs.env().context().get("ignore_missing_tags").map(Value::is_truthy).unwrap_or(false) {
                    // `raise RedirectWarning(message=..., action=...,
                    //  button_text=...)` (chart_template.py:1311-1330)
                    let kanban_view = recs.env().ref_("base.module_view_kanban", true).await?;
                    let kanban_id = record_id_of(&kanban_view, "base.module_view_kanban")?;
                    let category = recs
                        .env()
                        .ref_("base.module_category_accounting_localizations_account_charts", true)
                        .await?;
                    let category_id =
                        record_id_of(&category, "base.module_category_accounting_localizations_account_charts")?;
                    return Err(OdooError::RedirectWarning {
                        message: format!(
                            "Error while loading the localization: missing tax tag {format_tag} \
                             for country {country_name}. You should probably update your \
                             localization app first."
                        ),
                        action: v!({
                            "name": "Need to update",
                            "res_model": "ir.module.module",
                            "type": "ir.actions.act_window",
                            "views": v!([v!([kanban_id, "kanban"])]),
                            "context": v!({
                                "search_default_name": country_name,
                                "search_default_category_id": category_id,
                            }),
                        }),
                        button_text: "Update app".to_string(),
                        additional_context: Value::Null,
                    });
                    } else {
                    super::logger().error(format!(
                        "Error while loading the localization: missing tax tag {} for country {}. \
                         You should probably update your localization app first.",
                        format_tag,
                        country_name,
                    ));
                    continue;
                }
            }
        }
    }
    Ok(res)
}

method! {
    /// `_get_tag_mapper(self, country_id)` (chart_template.py:1292).
    ///
    /// The Python method returns the mapping closure; a function object
    /// cannot travel through the dynamic calling convention, so the port
    /// applies the mapping right away: the tags to map are passed as a list
    /// and the mapped tag values are returned — the shape `_deref_account_tags`
    /// uses the closure for (see the status file).
    pub async fn _get_tag_mapper(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_id: i64 = p.get("country_id", 0)?;
        let tags_value: Value = p.get("tags", Value::Null)?;
        p.done()?;
        let tags: Vec<&str> = tags_value
            .as_slice()
            .map(|items| items.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let mapped = mapping_getter(recs, country_id, &tags).await?;
        Ok(Ret::Value(Value::from_vec(mapped)))
    }
}

/// The body of `_deref_account_tags` (chart_template.py:1342): replace the
/// `tag_ids` string of every tax repartition line template by the mapped tag
/// ids (a `Command.set` of the mapped values).
pub(super) async fn deref_account_tags_body(
    recs: &Records,
    template_code: &str,
    tax_data: &mut Object,
) -> OdooResult<()> {
    let country_id = tag_mapper_country_id(recs, template_code).await?;
    for tax_values in tax_data.values_mut() {
        let Some(tax_values) = tax_values.as_object_mut() else {
            continue;
        };
        for field_name in ["repartition_line_ids", "invoice_repartition_line_ids", "refund_repartition_line_ids"] {
            let Some(elements) = tax_values.get_mut(field_name).and_then(Value::as_array_mut) else {
                continue;
            };
            for element in elements {
                // `case int() as command, _, {'tag_ids': str() as tags} as
                //  values if command in tuple(Command)`
                let Some((command, _id, values)) = command_parts(element) else {
                    continue;
                };
                if !is_command_code(command) {
                    continue;
                }
                let Some(items) = element.as_slice().map(<[Value]>::to_vec) else {
                    continue;
                };
                let Some(values) = values else {
                    continue;
                };
                let Some(tags) = values.get("tag_ids").and_then(Value::as_str) else {
                    continue;
                };
                let tag_names: Vec<&str> = tags.split(TAX_TAG_DELIMITER).collect();
                let mapped = mapping_getter(recs, country_id, &tag_names).await?;
                // `values['tag_ids'] = [Command.set(mapper(*tags.split('||')))]`
                let mut new_values = values.clone();
                new_values.insert(
                    "tag_ids".into(),
                    Value::from_vec(vec![Value::from_vec(vec![v!(6), v!(0), Value::from_vec(mapped)])]),
                );
                *element = Value::from_vec(vec![items[0].clone(), items[1].clone(), Value::Object(new_values)]);
            }
        }
    }
    Ok(())
}

method! {
    /// `_deref_account_tags(self, template_code, tax_data)` (chart_template.py:1342).
    pub async fn _deref_account_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        let tax_data_value: Value = p.get("tax_data", Value::Null)?;
        p.done()?;
        let mut tax_data = tax_data_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("tax_data must be a dict of tax templates"))?;
        deref_account_tags_body(recs, &template_code, &mut tax_data).await?;
        Ok(Ret::Value(Value::Object(tax_data)))
    }
}

/// `self._get_chart_template_mapping()[template_code]['country_id']`
/// (chart_template.py:1343): the country the tags are searched for (a missing
/// template code is the `KeyError` of the Python source).
async fn tag_mapper_country_id(recs: &Records, template_code: &str) -> OdooResult<i64> {
    let mapping = ret_object(
        recs.call("_get_chart_template_mapping", &[v!(true)], &Object::new()).await?,
        "_get_chart_template_mapping",
    )?;
    let template = super::require_key(&mapping, template_code)?;
    let template =
        template.as_object().ok_or_else(|| OdooError::internal("template data is not a dict"))?;
    let country_id = super::require_key(template, "country_id")?;
    country_id
        .as_i64()
        .ok_or_else(|| OdooError::internal("the template country_id is not an int"))
}

/// The module part of an xml_id (`^(?P<module>\w+)\.\w+$`,
/// chart_template.py:1302); `None` when the name is not an xml_id.
fn module_of_xmlid(tag: &str) -> Option<String> {
    static XMLID_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"^(?P<module>\w+)\.\w+$").expect("xmlid regex"));
    XMLID_RE
        .captures(tag)
        .and_then(|captures| captures.name("module"))
        .map(|module| module.as_str().to_string())
}

/// `record.id` of an `env.ref` result (an empty result is the `None` the
/// Python code would hit `AttributeError` on).
fn record_id_of(view: &Option<Records>, xml_id: &str) -> OdooResult<i64> {
    match view {
        Some(view) if !view.is_empty() => Ok(view.int_ids()?.first().copied().unwrap_or_default()),
        _ => Err(OdooError::internal(format!("env.ref did not find {xml_id}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::Arc;

    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the given overrides over the base method chains, most-derived
    /// first, like the registry composition does.
    fn install(mut class: ModelClass, overrides: Vec<Method>) -> ModelClass {
        let mut names: Vec<String> = Vec::new();
        let mut grouped: HashMap<String, Vec<Method>> = HashMap::new();
        for method in overrides {
            let name = method.name.to_string();
            if !grouped.contains_key(&name) {
                names.push(name.clone());
            }
            grouped.entry(name).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            let name = method.name.to_string();
            if !grouped.contains_key(&name) {
                names.push(name.clone());
            }
            grouped.entry(name).or_default().push(method);
        }
        for name in names {
            let list = grouped.remove(&name).unwrap_or_default();
            class.methods.insert(name, Arc::new(MethodChain::from_methods(list)));
        }
        class
    }

    /// A minimal class with the given fields (set up), for the models the
    /// CSV parsing walks.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, Vec::new())
    }

    /// The chart template model of the unit, with its methods installed (the
    /// `_get_parent_template` of `parse_csv_body` goes through it).
    fn chart_template_class() -> ModelClass {
        let mut class = ModelClass::new(
            "account.chart.template",
            super::super::AccountChartTemplate.meta(),
        );
        class.fields.insert(
            "id".to_string(),
            defined("account.chart.template", FieldDef::id()),
        );
        install(class, super::super::AccountChartTemplate.methods())
    }

    /// A registry with the chart template model and the stub models the CSV
    /// parsing walks (`account.account`, `account.tax` and its repartition
    /// lines), on a null-cursor superuser environment.
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db_csv", Vec::new());
        registry.set_model("account.chart.template", Arc::new(chart_template_class()));
        registry.set_model(
            "ir.module.module",
            Arc::new(stub_class(
                "ir.module.module",
                vec![
                    FieldDef::char("name"),
                    FieldDef::char("state"),
                    // the Json field the chart template mapping reads
                    FieldDef::json("account_templates"),
                ],
            )),
        );
        registry.set_model(
            "account.account",
            Arc::new(stub_class(
                "account.account",
                vec![
                    FieldDef::char("name"),
                    FieldDef::char("code"),
                    FieldDef::integer("sequence"),
                    FieldDef::boolean("active"),
                    FieldDef::float("amount"),
                    FieldDef::text("note"),
                ],
            )),
        );
        registry.set_model(
            "account.tax",
            Arc::new(stub_class(
                "account.tax",
                vec![
                    FieldDef::char("name"),
                    FieldDef::selection(
                        "amount_type",
                        odoo_orm::fields::SelectionSpec::Static(vec![
                            ("percent".to_string(), "Percent".to_string()),
                        ]),
                    ),
                    FieldDef::one2many("line_ids", "account.tax.repartition.line", "tax_id"),
                ],
            )),
        );
        registry.set_model(
            "account.tax.repartition.line",
            Arc::new(stub_class(
                "account.tax.repartition.line",
                vec![FieldDef::char("label")],
            )),
        );
        Environment::new(
            Cursor::null("test_db_csv"),
            odoo::init::SUPERUSER_ID,
            Object::new(),
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    /// Parse an inline CSV through the per-file loop of `_parse_csv`
    /// (`parse_csv_reader`), on the stub model ``model``.
    async fn parse_inline(model: &str, csv_data: &str) -> OdooResult<Object> {
        let env = test_env();
        let model_recs = env.try_model(model)?;
        let reader = csv::ReaderBuilder::new().flexible(true).from_reader(csv_data.as_bytes());
        let mut res = Object::new();
        parse_csv_reader(&env.model("account.chart.template"), reader, &model_recs, &mut res).await?;
        Ok(res)
    }

    /// The xmlid detector of `mapping_getter` (chart_template.py:1302): the
    /// module part of `^(?P<module>\w+)\.\w+$`, `None` otherwise.
    #[test]
    fn test_module_of_xmlid() {
        assert_eq!(module_of_xmlid("l10n_xx.my_tag"), Some("l10n_xx".to_string()));
        assert_eq!(module_of_xmlid("account.account_tag_investing"), Some("account".to_string()));
        assert_eq!(module_of_xmlid("no dot here"), None);
        assert_eq!(module_of_xmlid(".leading"), None);
        assert_eq!(module_of_xmlid("trailing."), None);
        // a random tag containing a dot but not matching the shape
        assert_eq!(module_of_xmlid("some.tag.name"), None);
    }

    /// `tag_mapper` parsing helpers are unreachable without the mapping; the
    /// `TAX_TAG_DELIMITER` split of `_deref_account_tags` is the Python
    /// `tags.split('||')`.
    #[test]
    fn test_tax_tag_delimiter_split() {
        let tags = "Tag one||Tag two||Tag three";
        assert_eq!(
            tags.split(TAX_TAG_DELIMITER).collect::<Vec<_>>(),
            ["Tag one", "Tag two", "Tag three"],
        );
        assert_eq!("single".split(TAX_TAG_DELIMITER).count(), 1);
    }

    /// `evaluate` (chart_template.py:1359): the char fields are stripped, the
    /// boolean/float cells become Python literals, the integer/text cells
    /// (types `integer` and `text` are not in the Python `('boolean', 'int',
    /// 'float')` tuple) stay raw strings, the `@` cells pass through, and a
    /// `/` key evaluates to `[]`.
    #[tokio::test]
    async fn test_evaluate_coercions() {
        let env = test_env();
        let account = env.model("account.account");
        assert_eq!(evaluate("name", "  Sales  ", &account).expect("name"), v!("Sales"));
        assert_eq!(evaluate("active", "True", &account).expect("active"), v!(true));
        assert_eq!(evaluate("active", "False", &account).expect("active"), v!(false));
        assert_eq!(evaluate("amount", "12.5", &account).expect("amount"), v!(12.5));
        // `type in ('boolean', 'int', 'float')` — the Odoo integer type is
        // `integer`, so the raw string passes through like in Python
        assert_eq!(evaluate("sequence", "5", &account).expect("sequence"), v!("5"));
        // `type == 'char'` only strips; the text type keeps the raw value
        assert_eq!(evaluate("note", "  raw  ", &account).expect("note"), v!("  raw  "));
        // `if '@' in key: return value`
        assert_eq!(
            evaluate("name@fr_FR", "  Ventes  ", &account).expect("name@fr_FR"),
            v!("  Ventes  "),
        );
        // `if '/' in key: return []`
        assert_eq!(evaluate("line_ids/x", "whatever", &account).expect("[]"), v!([]));
        // an empty cell returns as is
        assert_eq!(evaluate("name", "", &account).expect("empty"), v!(""));
    }

    /// `ast.literal_eval` semantics of the boolean/float cells: `True`,
    /// `False`, an int-shaped float, a float, and the ValueError on anything
    /// else.
    #[test]
    fn test_literal_eval() {
        assert_eq!(literal_eval("True").expect("true"), v!(true));
        assert_eq!(literal_eval("False").expect("false"), v!(false));
        assert_eq!(literal_eval("-3").expect("int"), v!(-3));
        assert_eq!(literal_eval("12.5").expect("float"), v!(12.5));
        assert!(literal_eval("not-a-literal").is_err());
    }

    /// `_parse_csv` on a plain rows file: the record dict keyed by `id`, the
    /// char fields stripped, the boolean/float cells evaluated, the unknown
    /// columns dropped, the `@` translations kept, the integer cells kept as
    /// strings (the Python `('boolean', 'int', 'float')` tuple has no
    /// `integer`), and a row without an `id` skipped.
    #[tokio::test]
    async fn test_parse_csv_rows_scalar_shape() {
        let data = "\
id,name,code,sequence,active,amount,name@fr_FR,unknown_col,note
sale,Sales Journal ,SJ,5,True,12.5,Ventes,ignored,some note
,Second row is skipped,y,z,1,0,w,ignored,x
";
        let res = parse_inline("account.account", data).await.expect("parsed");
        let rows: Vec<&str> = res.keys().map(String::as_str).collect();
        assert_eq!(rows, ["sale"]);
        let sale = res.get("sale").and_then(Value::as_object).expect("sale values");
        assert_eq!(sale.get("name"), Some(&v!("Sales Journal"))); // char → stripped
        assert_eq!(sale.get("code"), Some(&v!("SJ")));
        assert_eq!(sale.get("sequence"), Some(&v!("5"))); // integer → raw string
        assert_eq!(sale.get("active"), Some(&v!(true))); // boolean → literal
        assert_eq!(sale.get("amount"), Some(&v!(12.5))); // float → literal
        assert_eq!(sale.get("name@fr_FR"), Some(&v!("Ventes"))); // '@' → kept
        assert_eq!(sale.get("note"), Some(&v!("some note"))); // text → raw
        assert!(!sale.contains_key("unknown_col"));
    }

    /// The `/`-path commands: one `Command.create({})` per row on the first
    /// key of the path, the deeper cells written into the last command's
    /// values.
    #[tokio::test]
    async fn test_parse_csv_rows_command_path() {
        let data = "\
id,name,line_ids/label
tax1,VAT,First
tax1,VAT,Second
";
        let res = parse_inline("account.tax", data).await.expect("parsed");
        let tax = res.get("tax1").and_then(Value::as_object).expect("tax values");
        assert_eq!(tax.get("name"), Some(&v!("VAT")));
        let line_ids = tax.get("line_ids").and_then(Value::as_slice).expect("line_ids");
        // one create per row (the `create_added` set resets on every row)
        assert_eq!(line_ids.len(), 2);
        let first = line_ids.first().and_then(command_parts).expect("first command");
        assert_eq!(first.0, 0); // Command.create
        let values = first.2.expect("create values");
        assert_eq!(values.get("label"), Some(&v!("First")));
        let second = line_ids.get(1).and_then(command_parts).expect("second command");
        assert_eq!(second.2.and_then(|values| values.get("label")), Some(&v!("Second")));
    }

    /// The DictReader tolerance: a short row misses its cells (they read as
    /// the falsy `None` and are skipped), and an empty `id` cell skips the
    /// row.
    #[tokio::test]
    async fn test_parse_csv_rows_skips_empty_id_and_missing_cells() {
        let data = "\
id,name,line_ids/label
,Second row has an empty id
short,OnlyName
";
        let res = parse_inline("account.account", data).await.expect("parsed");
        assert_eq!(res.len(), 1);
        let short = res.get("short").and_then(Value::as_object).expect("short");
        assert_eq!(short.get("name"), Some(&v!("OnlyName")));
        assert!(!short.contains_key("line_ids"));
    }

    /// A header without an `id` column is the `KeyError` of `row['id']`,
    /// raised on the first data row.
    #[tokio::test]
    async fn test_parse_csv_rows_header_without_id_errors() {
        let err = parse_inline("account.account", "name,code\nx,y\n")
            .await
            .expect_err("KeyError: 'id'");
        assert!(err.to_string().contains("KeyError: 'id'"), "{err}");
    }

    /// A header-only (or empty) file parses to nothing, like `csv.DictReader`
    /// yielding no rows.
    #[tokio::test]
    async fn test_parse_csv_rows_header_only() {
        let res = parse_inline("account.account", "id,name,code\n").await.expect("parsed");
        assert!(res.is_empty());
    }

    /// `_parse_csv` on a module whose template file does not exist: the
    /// `FileNotFoundError` branch logs and returns no data.
    #[tokio::test]
    async fn test_parse_csv_body_missing_file_is_empty() {
        let env = test_env();
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let data = parse_csv_body(&recs, "generic_coa", "account.tax", Some("l10n_missing"))
            .await
            .expect("parsed");
        assert!(data.is_empty());
    }

    /// `_parse_csv` with an explicit module that does not match
    /// `[a-z0-9_]+` is the Python `assert` of chart_template.py:1357.
    #[tokio::test]
    async fn test_parse_csv_body_module_assert() {
        let env = test_env();
        let recs = env.model("account.chart.template").browse(vec![Id::Db(1)]);
        let err = parse_csv_body(&recs, "generic_coa", "account.tax", Some("Not A Module"))
            .await
            .expect_err("assertion");
        assert!(err.to_string().contains("AssertionError"), "{err}");
    }
}
