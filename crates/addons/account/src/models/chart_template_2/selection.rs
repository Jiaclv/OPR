//! Port of the template selection of `AccountChartTemplate`
//! (`odoo/addons/account/models/chart_template.py` lines 126-168):
//! `_get_chart_template_mapping`, `_select_chart_template`,
//! `_guess_chart_template` — plus `_get_parent_template` (1284-1290), which
//! walks the same mapping.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_value, ret_object, CHART_TEMPLATE_COUNTRY_FALLBACK};

method! {
    /// `_get_chart_template_mapping(self, get_all=False)` (chart_template.py:126).
    ///
    /// Get basic information about available CoA and their modules.
    ///
    /// :return: a mapping between the template code and a dictionary containing the
    ///          name, country id, country name, module dependencies and parent template
    ///
    /// The Python function reads the `account_templates` cache of every
    /// module to avoid a search (the values are always computed for all the
    /// modules at once, by this very function); the port runs the search —
    /// the ORM cache shortcut only avoids re-reading the Json column, the
    /// result is the same (see the status file).
    pub async fn _get_chart_template_mapping(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let get_all: bool = p.get("get_all", false)?;
        p.done()?;
        let modules = recs.model("ir.module.module").sudo(true);
        let domain = v!([v!(["state", "!=", "uninstallable"])]);
        let module_recs = modules.search(&domain, 0, None, None).await?;
        let mappings = module_recs.mapped("account_templates").await?;

        let mut mapping = Object::new();
        for template_value in &mappings {
            let Some(templates) = template_value.as_object() else {
                continue; // `if mapping` — an empty Json value is falsy
            };
            for (name, template) in templates {
                // `if get_all or template['visible']`
                let visible = template.get("visible").map(Value::is_truthy).unwrap_or(false);
                if get_all || visible {
                    mapping.insert(name.clone(), template.clone());
                }
            }
        }
        Ok(Ret::Value(Value::Object(mapping)))
    }
}

method! {
    /// `_select_chart_template(self, country=None)` (chart_template.py:150).
    ///
    /// Get the available templates in a format suited for Selection fields.
    pub async fn _select_chart_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_value: Option<Value> = p.opt("country")?;
        p.done()?;
        // `country = country if country is not None else self.env.company.country_id`
        let country_value = match country_value {
            Some(value) => value,
            None => recs.env().company().await?.get("country_id").await?,
        };
        let mut country = recs_of_country(&country_value, recs);
        // `if country and country.code:` — the fallback of the territories
        // without their own localization
        if !country.is_empty() {
            let code = field_or_false(&country, "code").await?;
            if code.is_truthy() {
                let code = code.to_string().to_lowercase();
                let fallback_code = CHART_TEMPLATE_COUNTRY_FALLBACK
                    .iter()
                    .find(|(territory, _)| *territory == code)
                    .map(|(_, parent)| *parent);
                if let Some(fallback_code) = fallback_code {
                    let xml_id = format!("base.{fallback_code}");
                    let fallback = recs.env().ref_(&xml_id, false).await?.unwrap_or_else(|| country.clone());
                    if !fallback.is_empty() {
                        country = fallback;
                    }
                }
            }
        }
        let chart_template_mapping =
            ret_object(recs.call("_get_chart_template_mapping", &[], &Object::new()).await?, "_get_chart_template_mapping")?;

        // `sorted(..., key=(lambda t: (t[0] != 'generic_coa' if not country
        // else t[1]['country_id'] != country.id)))` — a stable sort, `False`
        // (the current country / the generic chart) first
        let country_id = field_or_false(&country, "id").await?;
        let mut pairs: Vec<(String, Value)> = chart_template_mapping.into_iter().collect();
        pairs.sort_by(|(code_a, template_a), (code_b, template_b)| {
            let key = |code: &str, template: &Value| {
                if country.is_empty() {
                    code != "generic_coa"
                } else {
                    template
                        .get("country_id")
                        .map(|value| !value.py_eq(&country_id))
                        .unwrap_or(true)
                }
            };
            key(code_a, template_a).cmp(&key(code_b, template_b))
        });
        // `[(template_code, template['name']) for ...]`
        let result: Vec<Value> = pairs
            .into_iter()
            .map(|(template_code, template)| {
                Value::from_vec(vec![Value::from(template_code), template.get("name").cloned().unwrap_or(Value::Null)])
            })
            .collect();
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_guess_chart_template(self, country)` (chart_template.py:166).
    ///
    /// Guess the most appropriate template based on the country.
    pub async fn _guess_chart_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country: Value = p.get("country", Value::Null)?;
        p.done()?;
        // `self._select_chart_template(country)[0][0]` — an empty selection is
        // the `IndexError` of the Python source
        let selection = call_value(recs, "_select_chart_template", &[country], &Object::new()).await?;
        let first = selection
            .as_slice()
            .and_then(|items| items.first())
            .and_then(|pair| pair.as_slice())
            .and_then(|items| items.first())
            .cloned()
            .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
        Ok(Ret::Value(first))
    }
}

method! {
    /// `_get_parent_template(self, code)` (chart_template.py:1284): the
    /// template code and the codes of its parents, innermost first.
    pub async fn _get_parent_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut code: Value = p.get("code", Value::Null)?;
        p.done()?;
        let mut parents: Vec<Value> = Vec::new();
        let template_mapping = ret_object(
            recs.call("_get_chart_template_mapping", &[v!(true)], &Object::new()).await?,
            "_get_chart_template_mapping",
        )?;
        // `while template_mapping.get(code):` — a None code is never in the
        // mapping, so the loop ends on it like in Python
        while let Some(template) = code.as_str().and_then(|code| template_mapping.get(code)) {
            parents.push(code.clone());
            code = template.get("parent").cloned().unwrap_or(Value::Null);
        }
        Ok(Ret::Value(Value::from_vec(parents)))
    }
}

/// The `res.country` recordset a country value stands for (the Python code
/// passes recordsets, ids or nothing around through the template selection).
fn recs_of_country(value: &Value, recs: &Records) -> Records {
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
    recs.env().model("res.country").browse(ids)
}

/// `rec.field` on a possibly-empty recordset: an empty recordset reads every
/// field as the falsy `False` in Python.
async fn field_or_false(recs: &Records, fname: &str) -> OdooResult<Value> {
    if recs.is_empty() {
        return Ok(Value::Bool(false));
    }
    recs.get(fname).await
}
