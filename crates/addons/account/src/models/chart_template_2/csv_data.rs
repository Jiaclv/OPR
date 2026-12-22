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

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{command_parts, into_value, is_command_code, ret_object, TAX_TAG_DELIMITER};

// ---------------------------------------------------------------------------
// `_parse_csv` (chart_template.py:1351).
// ---------------------------------------------------------------------------

/// The body of `_parse_csv` (chart_template.py:1351): read the CSV files of
/// one model of the template (`data/template/<model>[-<template>].csv`) into
/// `{xml_id: values}`, parent templates last.
///
/// **Not ported yet**: the Python source parses the files with the `csv`
/// module (`csv.DictReader`) and no `csv` crate is in the unit's dependency
/// list — see the status file.
pub(super) async fn parse_csv_body(
    _recs: &Records,
    _template_code: &str,
    _model: &str,
    _module: Option<&str>,
) -> OdooResult<Object> {
    todo!("TODO(port): account/models/chart_template.py:1351 _parse_csv reads the template CSV files with csv.DictReader (needs the `csv` crate, not in the unit dependencies)")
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
}
