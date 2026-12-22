//! Port of the `AccountReportExpression` methods
//! (`odoo/addons/account/models/account_report.py` lines 727-1036)
//! (unit account-mdl-account_report).

use std::sync::LazyLock;

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;
use regex::Regex;

use super::{
    normalize_spaces, rec_ids_value, ret_records, ret_value, split_account_codes_terms,
    account_codes_term_prefix, AGGREGATION_ENGINE_FORMULA_REGEX, CROSS_REPORT_REGEX, engine_label,
    id_or_false,
};

/// The terms of an aggregation expression: `(line_code, [labels])`, in the
/// insertion order of the Python dict.
type TotalsByCode = Vec<(String, Vec<Value>)>;

/// Push into a `totals_by_code`-shaped set, Python `set.add` semantics.
fn totals_add(totals: &mut TotalsByCode, line_code: &str, label: Value) {
    if let Some(entry) = totals.iter_mut().find(|(code, _)| code == line_code) {
        if !entry.1.iter().any(|v| v.py_eq(&label)) {
            entry.1.push(label);
        }
    } else {
        totals.push((line_code.to_string(), vec![label]));
    }
}

/// `raise_formula_error(expression)` (account_report.py:738): the
/// ValidationError `self.env._(...)` builds from the expression fields.
async fn formula_error(expression: &Records) -> OdooError {
    let label = expression.get("label").await.unwrap_or(Value::Bool(false)).to_string();
    let line = expression
        .get("report_line_name")
        .await
        .unwrap_or(Value::Bool(false))
        .to_string();
    let formula = expression.get("formula").await.unwrap_or(Value::Bool(false)).to_string();
    OdooError::validation(format!(
        "Invalid formula for expression '{label}' of line '{line}': {formula}"
    ))
}

method! {
    /// `_check_carryover_target(self)` (account_report.py:727),
    /// `@api.constrains('carryover_target', 'label')`.
    pub async fn _check_carryover_target(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for expression in recs.iter() {
            let carryover_target = expression.get("carryover_target").await?;
            if carryover_target.is_truthy() {
                let label = expression.get("label").await?.to_string();
                if !label.starts_with("_carryover_") {
                    return Err(OdooError::user(
                        "You cannot use the field carryover_target in an expression that does not have the label starting with _carryover_",
                    ));
                }
                let target = carryover_target.to_string();
                let target_parts: Vec<&str> = target.split('.').collect();
                let valid = target_parts.len() == 2
                    && target_parts.iter().all(|part| !part.is_empty())
                    && target_parts[1].starts_with("_applied_carryover_");
                if !valid {
                    return Err(OdooError::user(
                        "When targeting an expression for carryover, the label of that expression must start with _applied_carryover_",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_formula(self)` (account_report.py:737), `@api.constrains('formula')`.
    pub async fn _check_formula(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // expressions_by_engine = self.grouped('engine') — the port keys the
        // groups by the canonical JSON of the value, the lookup uses the same
        let expressions_by_engine = recs.grouped_field("engine").await?;
        let of_engine = |engine: &str| {
            let key = Value::from(engine).to_json().to_string();
            expressions_by_engine
                .get(&key)
                .map(|(_, records)| records.clone())
                .unwrap_or_else(|| recs.browse(()))
        };

        for expression in of_engine("domain").iter() {
            // `ast.literal_eval(formula)` then
            // `self.env['account.move.line']._search(domain)` — the bare
            // `except:` turns any failure into the formula error
            let formula = expression.get("formula").await?.to_string();
            let check = async {
                let domain = odoo_tools::safe_eval::const_eval(&formula)?;
                recs.model("account.move.line").call("_search", &[domain], &Object::new()).await?;
                Ok::<(), OdooError>(())
            };
            if check.await.is_err() {
                return Err(formula_error(&expression).await);
            }
        }

        for expression in of_engine("account_codes").iter() {
            // cleaned_formula = re.sub(r'\s+', '', expression.formula)
            let formula = expression.get("formula").await?.to_string();
            let cleaned_formula: String = formula.chars().filter(|c| !c.is_whitespace()).collect();
            for token in split_account_codes_terms(&cleaned_formula) {
                if !token.is_empty() {
                    // token_match = ...match(token); prefix = ...['prefix']
                    let prefix = account_codes_term_prefix(&token);
                    let prefix = prefix.as_deref().unwrap_or_default();
                    if prefix.is_empty() {
                        return Err(formula_error(&expression).await);
                    }
                }
            }
        }

        for expression in of_engine("aggregation").iter() {
            let formula = expression.get("formula").await?.to_string();
            // AGGREGATION_ENGINE_FORMULA_REGEX.fullmatch(formula.strip())
            if !AGGREGATION_ENGINE_FORMULA_REGEX.is_match(formula.trim()) {
                return Err(formula_error(&expression).await);
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_auditable(self)` (account_report.py:766),
    /// `@api.depends('engine')`.
    pub async fn _compute_auditable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let auditable_engines = super::into_value(recs.call("_get_auditable_engines", &[], &Object::new()).await?);
        for expression in recs.iter() {
            let engine = expression.get("engine").await?;
            let is_auditable = auditable_engines
                .as_slice()
                .map(|engines| engines.iter().any(|value| value.py_eq(&engine)))
                .unwrap_or(false);
            expression.set("auditable", Value::Bool(is_auditable)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_model_id(self)` (account_report.py:772),
    /// `@api.depends('engine', 'formula')`.
    pub async fn _compute_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for expression in recs.iter() {
            let engine = expression.get("engine").await?;
            let formula = expression.get("formula").await?;
            if engine == v!("reference") && formula.is_truthy() {
                let domain = Value::from_vec([Value::from_vec([v!("model"), v!("="), Value::from(formula.to_string())])]);
                let model = recs.model("ir.model").search(&domain, 0, Some(1), None).await?;
                expression.set("model_id", id_or_false(&model)?).await?;
            } else {
                expression.set("model_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_model_id(self)` (account_report.py:780),
    /// `@api.onchange('model_id')`.
    pub async fn _inverse_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for expression in recs.iter() {
            if expression.get("engine").await? == v!("reference") {
                // `expression.formula = expression.model_id.model` — an empty
                // model_id gives False in Python
                let model_id = expression.recs("model_id").await?;
                let formula = if model_id.is_empty() {
                    Value::Bool(false)
                } else {
                    model_id.get("model").await?
                };
                expression.set("formula", formula).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_set_figure_type_for_reference_engine(self)` (account_report.py:786),
    /// `@api.onchange('engine')`.
    pub async fn _set_figure_type_for_reference_engine(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for expression in recs.iter() {
            if expression.get("engine").await? == v!("reference") {
                expression.set("figure_type", v!("many2one")).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_engine(self)` (account_report.py:792),
    /// `@api.constrains('engine', 'report_line_id')`.
    pub async fn _validate_engine(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for expression in recs.iter() {
            let engine = expression.get("engine").await?;
            if engine == v!("external") {
                let report_line = expression.recs("report_line_id").await?;
                let has_groupby = !report_line.is_empty()
                    && (report_line.get("groupby").await?.is_truthy()
                        || report_line.get("user_groupby").await?.is_truthy());
                if has_groupby {
                    // engine_description = dict(..._description_selection(self.env))
                    let engine_description = engine_label(engine.as_str().unwrap_or_default());
                    let report_line_display_name = report_line.get("display_name").await?;
                    return Err(OdooError::validation(format!(
                        "Groupby feature isn't supported by '{engine_description}' engine. \
                         Please remove the groupby value on '{report_line_display_name}'",
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_auditable_engines(self)` (account_report.py:802): the engines
    /// that support the auditing of their figures (Python returns a set).
    pub async fn _get_auditable_engines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["tax_tags", "domain", "account_codes", "external", "aggregation"])))
    }
}

method! {
    /// `_create_tax_tags(self, tag_name, country)` (account_report.py:805).
    pub async fn _create_tax_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tag_name: String = p.get("tag_name", String::new())?;
        let country: Value = p.get("country", Value::Bool(false))?;
        p.done()?;
        let country = recs.env().model("res.country").browse(super::ids_of_value(&country));
        let country_id = id_or_false(&country)?;
        let existing_tag = ret_records(
            recs.model("account.account.tag")
                .call("_get_tax_tags", &[v!(tag_name.clone()), country_id.clone()], &Object::new())
                .await?,
            "account.account.tag._get_tax_tags",
        )?;
        if existing_tag.is_empty() {
            let tag_vals = ret_value(
                recs.call(
                    "_get_tags_create_vals",
                    &[v!(tag_name), country_id.clone()],
                    &vals! {"existing_tag": rec_ids_value(&existing_tag)?},
                )
                .await?,
                "account.report.expression._get_tags_create_vals",
            )?;
            recs.model("account.account.tag").call("create", &[tag_vals], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (account_report.py:812) —
    /// `@api.model_create_multi`. OVERRIDE: create the corresponding
    /// account.account.tag objects when instantiating an expression with
    /// engine 'tax_tags'.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let result = ret_records(cx.call_super(recs, args, kwargs).await?, "create")?;

        for expression in result.iter() {
            let engine = expression.get("engine").await?;
            // tag_name = re.sub(r'\s+', ' ', expression.formula.strip()) if engine == 'tax_tags' else None
            let tag_name = if engine == v!("tax_tags") {
                let formula = expression.get("formula").await?.to_string();
                Some(normalize_spaces(formula.trim()))
            } else {
                None
            };
            if let Some(tag_name) = tag_name.filter(|name| !name.is_empty()) {
                let country_id = expression
                    .recs("report_line_id")
                    .await?
                    .recs("report_id")
                    .await?
                    .recs("country_id")
                    .await?;
                recs.call("_create_tax_tags", &[v!(tag_name), rec_ids_value(&country_id)?], &Object::new())
                    .await?;
            }
        }
        Ok(Ret::Records(result))
    }
}

method! {
    /// `write(self, vals)` (account_report.py:826). OVERRIDE: keep the tax
    /// tags in sync with the formulas of the tax_tags expressions.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let tax_tags_expressions = recs
            .filtered(|x| Box::pin(async move { Ok(x.get("engine").await? == v!("tax_tags")) }))
            .await?;

        if vals.get("engine").is_some_and(|engine| *engine == v!("tax_tags")) {
            // We already generate the tags for the expressions receiving a new engine
            let mut tags_create_vals: Vec<Value> = Vec::new();
            let others = recs.difference(&tax_tags_expressions)?;
            for expression_with_new_engine in others.iter() {
                // tag_name = vals.get('formula') or expression_with_new_engine.formula
                let tag_name = match vals.get("formula").filter(|formula| formula.is_truthy()) {
                    Some(formula) => formula.to_string(),
                    None => expression_with_new_engine.get("formula").await?.to_string(),
                };
                let tag_name = normalize_spaces(tag_name.trim());
                let country_id = expression_with_new_engine
                    .recs("report_line_id")
                    .await?
                    .recs("report_id")
                    .await?
                    .recs("country_id")
                    .await?;
                let existing = ret_records(
                    recs.model("account.account.tag")
                        .call("_get_tax_tags", &[v!(tag_name.clone()), id_or_false(&country_id)?], &Object::new())
                        .await?,
                    "account.account.tag._get_tax_tags",
                )?;
                if existing.is_empty() {
                    let create_vals = ret_value(
                        recs.model("account.report.expression")
                            .call("_get_tags_create_vals", &[v!(tag_name), id_or_false(&country_id)?], &Object::new())
                            .await?,
                        "account.report.expression._get_tags_create_vals",
                    )?;
                    if let Some(items) = create_vals.as_slice() {
                        tags_create_vals.extend(items.iter().cloned());
                    }
                }
            }
            recs.model("account.account.tag")
                .call("create", &[Value::from_vec(tags_create_vals)], &Object::new())
                .await?;
        }

        // In case the engine is changed we don't propagate any change to the
        // tags themselves
        let engine_changed = vals
            .get("engine")
            .is_some_and(|engine| engine.is_truthy() && *engine != v!("tax_tags"));
        if !vals.contains_key("formula") || engine_changed {
            return cx.call_super(recs, args, kwargs).await;
        }

        // former_formulas_by_country = defaultdict(list), keyed by the country
        // of the line's report (Python keys by the country recordset)
        let mut former_formulas_by_country: Vec<(Value, Vec<Value>)> = Vec::new();
        for expr in tax_tags_expressions.iter() {
            let country_id = expr
                .recs("report_line_id")
                .await?
                .recs("report_id")
                .await?
                .recs("country_id")
                .await?;
            let key = id_or_false(&country_id)?;
            let formula = expr.get("formula").await?;
            if let Some(entry) = former_formulas_by_country.iter_mut().find(|(key_, _)| key_.py_eq(&key)) {
                entry.1.push(formula);
            } else {
                former_formulas_by_country.push((key, vec![formula]));
            }
        }

        let result = cx.call_super(recs, args, kwargs).await?;
        let new_formula = vals.get("formula").cloned().unwrap_or(Value::Bool(false));
        for (country_id, former_formulas_list) in &former_formulas_by_country {
            for former_formula in former_formulas_list {
                let new_tax_tags = ret_records(
                    recs.model("account.account.tag")
                        .call("_get_tax_tags", &[new_formula.clone(), country_id.clone()], &Object::new())
                        .await?,
                    "account.account.tag._get_tax_tags",
                )?;

                if new_tax_tags.is_empty() {
                    // If new tags already exist, nothing to do; else, we must
                    // create them or update existing tags.
                    let former_tax_tags = ret_records(
                        recs.model("account.account.tag")
                            .call("_get_tax_tags", &[former_formula.clone(), country_id.clone()], &Object::new())
                            .await?,
                        "account.account.tag._get_tax_tags",
                    )?;
                    let related_expressions = if former_tax_tags.is_empty() {
                        former_tax_tags.clone()
                    } else {
                        ret_records(
                            former_tax_tags
                                .call("_get_related_tax_report_expressions", &[], &Object::new())
                                .await?,
                            "account.account.tag._get_related_tax_report_expressions",
                        )?
                    };
                    // `former_tax_tags and all(tag_expr in self for tag_expr in ...)`:
                    // we're changing the formula of all the expressions using
                    // that tag — rename the tag
                    let renaming = !former_tax_tags.is_empty() && recs.contains(&related_expressions)?;
                    if renaming {
                        // former_tax_tags._update_field_translations('name',
                        // {'en_US': vals['formula'].lstrip('-')})
                        let translation = new_formula.to_string().trim_start_matches('-').to_string();
                        let translations = vals! {"en_US": translation};
                        former_tax_tags
                            .call("_update_field_translations", &[v!("name"), Value::Object(translations)], &Object::new())
                            .await?;
                    } else {
                        // Else, create a new tag. Its compute functions will
                        // make sure it is properly linked to the expressions
                        let tag_vals = ret_value(
                            recs.model("account.report.expression")
                                .call("_get_tags_create_vals", &[new_formula.clone(), country_id.clone()], &Object::new())
                                .await?,
                            "account.report.expression._get_tags_create_vals",
                        )?;
                        recs.model("account.account.tag").call("create", &[tag_vals], &Object::new()).await?;
                    }
                }
            }
        }
        Ok(result)
    }
}

method! {
    /// `_unlink_archive_used_tags(self)` (account_report.py:872),
    /// `@api.ondelete(at_uninstall=False)`: manage the unlink or archive of
    /// tax_tags when account.report.expression are deleted. If a tag is still
    /// in use on amls, we archive it.
    pub async fn _unlink_archive_used_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let expressions_tags = ret_records(recs.call("_get_matching_tags", &[], &Object::new()).await?, "_get_matching_tags")?;
        let mut tags_to_archive = expressions_tags.browse(());
        let mut tags_to_unlink = expressions_tags.browse(());
        // `('id', 'not in', self.ids)` — a plain list, empty stays empty
        let own_ids = Value::from_vec(recs.int_ids()?.into_iter().map(Value::Int).collect::<Vec<_>>());
        for tag in expressions_tags.iter() {
            // `tag.with_context(lang='en_US').name`
            let tag_name = tag.with_context(vals! {"lang": "en_US"}).get("name").await?;
            let country_id = tag.recs("country_id").await?;
            // `[('engine', '=', 'tax_tags'), ('formula', '=', ...), ('report_line_id.report_id.country_id', '=', ...), ('id', 'not in', self.ids)]`
            let domain = Value::from_vec([
                Value::from_vec([v!("engine"), v!("="), v!("tax_tags")]),
                Value::from_vec([v!("formula"), v!("="), tag_name]),
                Value::from_vec([v!("report_line_id.report_id.country_id"), v!("="), id_or_false(&country_id)?]),
                Value::from_vec([v!("id"), v!("not in"), own_ids.clone()]),
            ]);
            let other_expression_using_tag = recs
                .model("account.report.expression")
                .sudo(true)
                .search(&domain, 0, Some(1), None)
                .await?;
            if other_expression_using_tag.is_empty() {
                let tag_domain = Value::from_vec([Value::from_vec([v!("tax_tag_ids"), v!("in"), id_or_false(&tag)?])]);
                let aml_using_tag = recs
                    .model("account.move.line")
                    .sudo(true)
                    .search(&tag_domain, 0, Some(1), None)
                    .await?;
                if !aml_using_tag.is_empty() {
                    tags_to_archive = tags_to_archive.union_one(&tag)?;
                } else {
                    tags_to_unlink = tags_to_unlink.union_one(&tag)?;
                }
            }
        }

        if !tags_to_archive.is_empty() || !tags_to_unlink.is_empty() {
            let all_tags = tags_to_archive.concat(tags_to_unlink.iter())?;
            let rep_domain = Value::from_vec([Value::from_vec([v!("tag_ids"), v!("in"), rec_ids_value(&all_tags)?])]);
            let rep_lines_with_tag = recs
                .model("account.tax.repartition.line")
                .sudo(true)
                .search(&rep_domain, 0, None, None)
                .await?;
            // `{'tag_ids': [Command.unlink(tag.id) for ...]}` — the (3, id)
            // command tuples
            let unlink_commands: Vec<Value> = all_tags
                .ids()
                .iter()
                .map(|id| Value::Tuple(vec![Value::Int(Command::Unlink.code()), id.to_value()]))
                .collect();
            rep_lines_with_tag.write(vals! {"tag_ids": Value::from_vec(unlink_commands)}).await?;
            tags_to_archive.set("active", Value::Bool(false)).await?;
            tags_to_unlink.unlink().await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (account_report.py:901),
    /// `@api.depends('report_line_name', 'label')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for expr in recs.iter() {
            let report_line_name = expr.get("report_line_name").await?.to_string();
            let label = expr.get("label").await?.to_string();
            expr.set("display_name", format!("{report_line_name} [{label}]")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_expand_aggregations(self, no_cross_report_expansion=False)`
    /// (account_report.py:905): return self and its full aggregation
    /// expression dependency.
    pub async fn _expand_aggregations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let no_cross_report_expansion: bool = p.get("no_cross_report_expansion", false)?;
        p.done()?;
        let mut result = recs.clone();
        let mut to_expand = recs
            .filtered(|x| Box::pin(async move { Ok(x.get("engine").await? == v!("aggregation")) }))
            .await?;
        while !to_expand.is_empty() {
            let mut domains: Vec<Value> = Vec::new();
            let mut sub_expressions = recs.model("account.report.expression").browse(());

            for candidate_expr in to_expand.iter() {
                let formula = candidate_expr.get("formula").await?;
                if formula == v!("sum_children") {
                    // candidate_expr.report_line_id.children_ids.expression_ids
                    //     .filtered(lambda e: e.label == candidate_expr.label)
                    let label = candidate_expr.get("label").await?;
                    let children_expressions = candidate_expr
                        .recs("report_line_id")
                        .await?
                        .recs("children_ids")
                        .await?
                        .recs("expression_ids")
                        .await?;
                    let matching = children_expressions
                        .filtered(|e| {
                            let label = label.clone();
                            Box::pin(async move { Ok(e.get("label").await? == label) })
                        })
                        .await?;
                    sub_expressions = sub_expressions.union(matching.iter())?;
                } else {
                    // labels_by_code = candidate_expr._get_aggregation_terms_details()
                    let labels_by_code = object_of(
                        candidate_expr.call("_get_aggregation_terms_details", &[], &Object::new()).await?,
                        "_get_aggregation_terms_details",
                    )?;

                    let cross_report_domain: Value;
                    let subformula = candidate_expr.get("subformula").await?;
                    if subformula.is_truthy() && subformula.to_string().starts_with("cross_report") {
                        if no_cross_report_expansion {
                            continue;
                        }
                        let subformula_str = subformula.to_string();
                        let Some(subformula_match) = CROSS_REPORT_REGEX.captures(&subformula_str) else {
                            let (report_name, line_name, label) =
                                expression_context(&candidate_expr).await?;
                            return Err(OdooError::user(format!(
                                "In report '{report_name}', on line '{line_name}', with label '{label}',\n\
                                 The format of the cross report expression is invalid. \n\
                                 Expected: cross_report(<report_id>|<xml_id>[,force_date_sope])\
                                 Example:  cross_report(my_module.my_report) or cross_report(123)"
                            )));
                        };
                        let cross_report_value = subformula_match["report"].to_string();
                        // try: report_id = int(value) except ValueError: env.ref(...)
                        let report_id = match cross_report_value.parse::<i64>() {
                            Ok(id) => Some(id),
                            Err(_) => {
                                let record = recs.env().ref_(&cross_report_value, false).await?;
                                record.and_then(|record| record.ids().first().and_then(Id::as_i64))
                            }
                        };
                        let Some(report_id) = report_id else {
                            let (report_name, line_name, label) =
                                expression_context(&candidate_expr).await?;
                            return Err(OdooError::user(format!(
                                "In report '{report_name}', on line '{line_name}', with label '{label}',\n\
                                 Failed to parse the cross report id or xml_id.\n"
                            )));
                        };
                        let own_report_id = candidate_expr
                            .recs("report_line_id")
                            .await?
                            .recs("report_id")
                            .await?
                            .id()?
                            .as_i64();
                        if Some(report_id) == own_report_id {
                            return Err(OdooError::user("You cannot use cross report on itself"));
                        }
                        cross_report_domain = Value::from_vec([v!("report_line_id.report_id"), v!("="), v!(report_id)]);
                    } else {
                        let report_id = candidate_expr
                            .recs("report_line_id")
                            .await?
                            .recs("report_id")
                            .await?
                            .id()?
                            .as_i64()
                            .ok_or_else(|| {
                                OdooError::internal("the report of a saved expression has no id")
                            })?;
                        cross_report_domain = Value::from_vec([v!("report_line_id.report_id"), v!("="), v!(report_id)]);
                    }

                    // for line_code, expr_labels in labels_by_code.items():
                    //     dependency_domain = [..., ('label', 'in', tuple(expr_labels))] + cross_report_domain
                    for (line_code, expr_labels) in labels_by_code.iter() {
                        let labels = expr_labels.as_slice().map(|items| items.to_vec()).unwrap_or_default();
                        let dependency_domain = Value::from_vec([
                            Value::from_vec([v!("report_line_id.code"), v!("="), v!(line_code)]),
                            Value::from_vec([v!("label"), v!("in"), Value::from_vec(labels)]),
                            cross_report_domain.clone(),
                        ]);
                        domains.push(dependency_domain);
                    }
                }
            }

            if !domains.is_empty() {
                // self.env['account.report.expression'].search(Domain.OR(domains))
                let combined = Value::from_vec(domains);
                let or_domain = Domain::or_values(&combined)?;
                let or_value = Value::from_vec(or_domain.iter_legacy());
                let found = recs.model("account.report.expression").search(&or_value, 0, None, None).await?;
                sub_expressions = sub_expressions.union(found.iter())?;
            }

            // to_expand = sub_expressions.filtered(lambda x: x.engine == 'aggregation' and x not in result)
            let mut next = recs.browse(());
            for x in sub_expressions.iter() {
                let is_aggregation = x.get("engine").await? == v!("aggregation");
                let in_result = result.contains(&x)?;
                if is_aggregation && !in_result {
                    next = next.union_one(&x)?;
                }
            }
            to_expand = next;
            result = result.union(sub_expressions.iter())?;
        }
        Ok(Ret::Records(result))
    }
}

/// The `(report display name, line name, label)` of the cross-report error
/// messages (account_report.py:930-932, 944-946).
async fn expression_context(candidate_expr: &Records) -> OdooResult<(String, String, String)> {
    let report_display_name = candidate_expr
        .recs("report_line_id")
        .await?
        .recs("report_id")
        .await?
        .get("display_name")
        .await?
        .to_string();
    let line_name = candidate_expr.get("report_line_name").await?.to_string();
    let label = candidate_expr.get("label").await?.to_string();
    Ok((report_display_name, line_name, label))
}

method! {
    /// `_get_aggregation_terms_details(self)` (account_report.py:967): compute
    /// the details of each aggregation expression in self, and return them in
    /// the form of a single dict aggregating all the results.
    ///
    /// Example of aggregation details:
    /// formula 'A.balance + B.balance + A.other'
    /// will return: {'A': {'balance', 'other'}, 'B': {'balance'}}
    pub async fn _get_aggregation_terms_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // totals_by_code = defaultdict(set)
        let mut totals_by_code: TotalsByCode = Vec::new();
        for expression in recs.iter() {
            let engine = expression.get("engine").await?;
            if engine != v!("aggregation") {
                return Err(OdooError::user(
                    "Cannot get aggregation details from a line not using 'aggregation' engine",
                ));
            }
            let formula = expression.get("formula").await?.to_string();
            for term in super::split_expression_terms(&formula) {
                // term might be empty if the formula contains a negative term
                if !term.is_empty() && !super::is_number_term(&term) {
                    let mut parts = term.split('.');
                    let (line_code, total_name) = match (parts.next(), parts.next(), parts.next()) {
                        (Some(line_code), Some(total_name), None) => (line_code, total_name),
                        _ => {
                            return Err(OdooError::internal(format!(
                                "ValueError: not enough or too many values to unpack (expected 2): {term:?}"
                            )));
                        }
                    };
                    totals_add(&mut totals_by_code, line_code, v!(total_name));
                }
            }

            let subformula = expression.get("subformula").await?;
            if subformula.is_truthy() {
                static IF_OTHER_EXPR_REGEX: LazyLock<Regex> = LazyLock::new(|| {
                    Regex::new(r"if_other_expr_(above|below)\((?<line_code>.+)[.](?<expr_label>.+),.+\)").unwrap()
                });
                if let Some(if_other_expr_match) = IF_OTHER_EXPR_REGEX.captures(&subformula.to_string()) {
                    totals_add(
                        &mut totals_by_code,
                        &if_other_expr_match["line_code"],
                        v!(&if_other_expr_match["expr_label"]),
                    );
                }
            }
        }
        let mut totals = Object::new();
        for (line_code, labels) in totals_by_code {
            totals.insert(line_code, Value::from_vec(labels));
        }
        Ok(Ret::Value(Value::Object(totals)))
    }
}

method! {
    /// `_get_matching_tags(self)` (account_report.py:992): return all the
    /// signed account.account.tags records whose name matches any of the
    /// formulas of the tax_tags expressions contained in self.
    pub async fn _get_matching_tags(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let tag_expressions = recs
            .filtered(|x| Box::pin(async move { Ok(x.get("engine").await? == v!("tax_tags")) }))
            .await?;
        if tag_expressions.is_empty() {
            return Ok(recs.model("account.account.tag").into());
        }

        let mut or_domains: Vec<Value> = Vec::new();
        for tag_expression in tag_expressions.iter() {
            let country_id = tag_expression
                .recs("report_line_id")
                .await?
                .recs("report_id")
                .await?
                .recs("country_id")
                .await?;
            let domain = ret_value(
                recs.model("account.account.tag")
                    .call(
                        "_get_tax_tags_domain",
                        &[tag_expression.get("formula").await?, id_or_false(&country_id)?],
                        &Object::new(),
                    )
                    .await?,
                "account.account.tag._get_tax_tags_domain",
            )?;
            or_domains.push(domain);
        }
        let combined = Value::from_vec(or_domains);
        let or_domain = Domain::or_values(&combined)?;
        let or_value = Value::from_vec(or_domain.iter_legacy());
        let tags = recs
            .model("account.account.tag")
            .with_context(vals! {"active_test": false, "lang": "en_US"})
            .search(&or_value, 0, None, None)
            .await?;
        Ok(Ret::Records(tags))
    }
}

method! {
    /// `_get_tags_create_vals(self, tag_name, country_id, existing_tag=None)`
    /// (account_report.py:1007), `@api.model`.
    pub async fn _get_tags_create_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let tag_name: String = p.get("tag_name", String::new())?;
        let country_id: Value = p.get("country_id", Value::Bool(false))?;
        let existing_tag: Value = p.opt("existing_tag")?.unwrap_or(Value::Bool(false));
        p.done()?;
        // `tag_name.lstrip('-')`
        let name = tag_name.trim_start_matches('-').to_string();
        let tag_vals = vals! {
            "name": name,
            "applicability": "taxes",
            "country_id": country_id,
        };
        let mut res: Vec<Value> = Vec::new();
        if !existing_tag.is_truthy() {
            res.push(Value::Object(tag_vals));
        }
        Ok(Ret::Value(Value::from_vec(res)))
    }
}

method! {
    /// `_get_carryover_target_expression(self, options)` (account_report.py:1018).
    pub async fn _get_carryover_target_expression(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let options: Value = p.get("options", Value::Bool(false))?;
        p.done()?;
        let _ = options;
        recs.ensure_one()?;

        let carryover_target = recs.get("carryover_target").await?;
        if carryover_target.is_truthy() {
            let target = carryover_target.to_string();
            let mut parts = target.split('.');
            let (line_code, expr_label) = match (parts.next(), parts.next(), parts.next()) {
                (Some(line_code), Some(expr_label), None) => (line_code, expr_label),
                _ => {
                    return Err(OdooError::internal(format!(
                        "ValueError: not enough or too many values to unpack (expected 2): {target:?}"
                    )));
                }
            };
            let report_id = id_or_false(&recs.recs("report_line_id").await?.recs("report_id").await?)?;
            let domain = Value::from_vec([
                Value::from_vec([v!("report_line_id.code"), v!("="), v!(line_code)]),
                Value::from_vec([v!("label"), v!("="), v!(expr_label)]),
                Value::from_vec([v!("report_line_id.report_id"), v!("="), report_id]),
            ]);
            let found = recs
                .model("account.report.expression")
                .search(&domain, 0, None, None)
                .await?;
            return Ok(Ret::Records(found));
        }

        // main_expr_label = re.sub("^_carryover_", '', self.label)
        let label = recs.get("label").await?.to_string();
        let main_expr_label = label.strip_prefix("_carryover_").unwrap_or(&label).to_string();
        let target_label = format!("_applied_carryover_{main_expr_label}");
        let auto_chosen_target = recs
            .recs("report_line_id")
            .await?
            .recs("expression_ids")
            .await?
            .filtered(|x| {
                let target_label = target_label.clone();
                Box::pin(async move { Ok(x.get("label").await? == v!(target_label)) })
            })
            .await?;

        if auto_chosen_target.is_empty() {
            return Err(OdooError::user(format!(
                "Could not determine carryover target automatically for expression {label}."
            )));
        }
        Ok(Ret::Records(auto_chosen_target))
    }
}

/// The dict a dynamic call returned, when it must carry one.
pub(crate) fn object_of(value: Ret, what: &str) -> OdooResult<Object> {
    match value {
        Ret::Value(value) => value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("{what} did not return a dict"))),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

// ---------------------------------------------------------------------------
// Tests (the pure logic once the expression fields are in the cache; the
// fixtures use a null-cursor environment).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::super::test_fixture::{block_on, cached};
    use super::*;

    fn expression_with(id: i64, values: Object) -> Records {
        cached("account.report.expression", id, values)
    }

    #[test]
    fn test_check_carryover_target() {
        // account_report.py:727-734
        let cases: Vec<(Value, Value, bool, &str)> = vec![
            // (carryover_target, label, valid, message)
            (v!(""), v!("_carryover_x"), true, ""),
            (v!("code.balance"), v!("balance"), false, "carryover_target"),
            (v!("code.balance"), v!("_carryover_balance"), false, "_applied_carryover_"),
            (v!("code._applied_carryover_balance"), v!("_carryover_balance"), true, ""),
            (v!("a.b.c"), v!("_carryover_balance"), false, "_applied_carryover_"),
            (v!("._applied_carryover_x"), v!("_carryover_balance"), false, "_applied_carryover_"),
        ];
        for (target, label, valid, message) in cases {
            let target_display = format!("{target:?}");
            let label_display = format!("{label:?}");
            let expression = expression_with(1, vals! {"carryover_target": target, "label": label});
            let error = block_on(async { expression.call("_check_carryover_target", &[], &Object::new()).await });
            assert_eq!(error.is_ok(), valid, "{target_display} {label_display}");
            if let Err(error) = error {
                assert!(error.to_string().contains(message), "{error}");
            }
        }
    }

    #[test]
    fn test_check_formula_account_codes_and_aggregation() {
        // account_report.py:751-762
        let cases: Vec<(&str, &str, bool, &str)> = vec![
            ("account_codes", "test(12)", false, "Invalid formula for expression 'balance' of line 'Line X': test(12)"),
            ("account_codes", "441100+441100D", true, ""),
            ("account_codes", "tag(tax_1)", true, ""),
            ("account_codes", "CD", false, "Invalid formula"),
            ("aggregation", "test_line_1.balance + test_line_2.balance", true, ""),
            ("aggregation", "sum_children", true, ""),
            ("aggregation", "bad formula!", false, "Invalid formula"),
        ];
        for (engine, formula, valid, message) in cases {
            let expression = expression_with(
                1,
                vals! {
                    "engine": engine,
                    "formula": formula,
                    "label": "balance",
                    "report_line_name": "Line X",
                },
            );
            let error = block_on(async { expression.call("_check_formula", &[], &Object::new()).await });
            assert_eq!(error.is_ok(), valid, "{engine} {formula}");
            if let Err(error) = error {
                assert!(error.to_string().contains(message), "{engine} {formula}: {error}");
            }
        }
    }

    #[test]
    fn test_compute_auditable_and_engines() {
        // account_report.py:766-769, 802-803
        let tax_tags = expression_with(1, vals! {"engine": "tax_tags"});
        let custom = expression_with(2, vals! {"engine": "custom"});
        let both = cached("account.report.expression", 3, Object::new())
            .env()
            .model("account.report.expression")
            .browse(vec![Id::Db(1), Id::Db(2)]);
        block_on(async {
            both.call("_compute_auditable", &[], &Object::new()).await.unwrap();
            assert_eq!(tax_tags.get("auditable").await.unwrap(), v!(true));
            assert_eq!(custom.get("auditable").await.unwrap(), v!(false));
        });
    }

    #[test]
    fn test_validate_engine_refuses_external_with_groupby() {
        // account_report.py:792-800
        cached("account.report.line", 5, vals! {"groupby": v!("partner_id"), "display_name": "My Line"});
        let expression = expression_with(1, vals! {"engine": "external", "report_line_id": v!(5)});
        let error = block_on(async { expression.call("_validate_engine", &[], &Object::new()).await });
        let error = error.expect_err("a groupby with the external engine must fail");
        let message = error.to_string();
        assert!(message.contains("Groupby feature isn't supported by 'External Value' engine"), "{message}");
        assert!(message.contains("My Line"), "{message}");

        // without a groupby the constraint passes
        cached(
            "account.report.line",
            6,
            vals! {"groupby": v!(""), "user_groupby": v!(""), "display_name": "Plain Line"},
        );
        let expression = expression_with(2, vals! {"engine": "external", "report_line_id": v!(6)});
        let result = block_on(async { expression.call("_validate_engine", &[], &Object::new()).await });
        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn test_compute_display_name() {
        // account_report.py:901-903
        let expression = expression_with(1, vals! {"report_line_name": "Total", "label": "balance"});
        block_on(async {
            expression.call("_compute_display_name", &[], &Object::new()).await.unwrap();
            assert_eq!(expression.get("display_name").await.unwrap(), v!("Total [balance]"));
        });
    }

    #[test]
    fn test_get_aggregation_terms_details() {
        // account_report.py:967-990: the doctest of the docstring
        let expression = expression_with(
            1,
            vals! {"engine": "aggregation", "formula": "A.balance + B.balance + A.other", "subformula": v!("")},
        );
        let details = block_on(async {
            super::object_of(
                expression.call("_get_aggregation_terms_details", &[], &Object::new()).await?,
                "_get_aggregation_terms_details",
            )
        })
        .unwrap();
        let codes: Vec<&str> = details.keys().map(String::as_str).collect();
        assert_eq!(codes, vec!["A", "B"]);
        assert_eq!(details.get("A").unwrap(), &v!(["balance", "other"]));
        assert_eq!(details.get("B").unwrap(), &v!(["balance"]));

        // a subformula `if_other_expr_above(line_code.label, ...)` adds a term
        let expression = expression_with(
            2,
            vals! {
                "engine": "aggregation",
                "formula": "test_line_1.balance",
                "subformula": "if_other_expr_above(test_line_1.balance, USD(0))",
            },
        );
        let details = block_on(async {
            super::object_of(
                expression.call("_get_aggregation_terms_details", &[], &Object::new()).await?,
                "_get_aggregation_terms_details",
            )
        })
        .unwrap();
        assert_eq!(details.get("test_line_1").unwrap(), &v!(["balance"]));

        // a number term and an empty term (negative term) are skipped
        let expression = expression_with(
            3,
            vals! {"engine": "aggregation", "formula": "-5 + 2 + A.balance", "subformula": v!("")},
        );
        let details = block_on(async {
            super::object_of(
                expression.call("_get_aggregation_terms_details", &[], &Object::new()).await?,
                "_get_aggregation_terms_details",
            )
        })
        .unwrap();
        assert_eq!(details.get("A").unwrap(), &v!(["balance"]));
        assert!(details.get("5").is_none());
    }

    #[test]
    fn test_get_aggregation_terms_details_refuses_other_engines() {
        // account_report.py:977
        let expression = expression_with(1, vals! {"engine": "domain", "formula": "[]"});
        let error = block_on(async {
            expression.call("_get_aggregation_terms_details", &[], &Object::new()).await
        });
        let message = error.expect_err("only aggregation expressions have details").to_string();
        assert!(message.contains("Cannot get aggregation details from a line not using 'aggregation' engine"));
    }

    #[test]
    fn test_get_tags_create_vals() {
        // account_report.py:1007-1016
        let recs = cached("account.report.expression", 1, Object::new());
        let vals = block_on(async {
            super::ret_value(
                recs.call("_get_tags_create_vals", &[v!("-42TA0001"), v!(231)], &Object::new()).await?,
                "_get_tags_create_vals",
            )
        })
        .unwrap();
        let items = vals.as_slice().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].get("name").unwrap(), &v!("42TA0001")); // lstrip('-')
        assert_eq!(items[0].get("applicability").unwrap(), &v!("taxes"));
        assert_eq!(items[0].get("country_id").unwrap(), &v!(231));

        // an existing tag creates nothing
        let vals = block_on(async {
            super::ret_value(
                recs.call(
                    "_get_tags_create_vals",
                    &[v!("-42TA0001"), v!(231)],
                    &vals! {"existing_tag": v!([1])},
                )
                .await?,
                "_get_tags_create_vals",
            )
        })
        .unwrap();
        assert!(vals.as_slice().unwrap().is_empty());
    }

    #[test]
    fn test_get_carryover_target_expression_auto_target() {
        // account_report.py:1029-1036: the label gives the target expression
        cached("account.report.line", 5, vals! {"expression_ids": v!([10, 11])});
        expression_with(10, vals! {"label": "balance", "report_line_id": v!(5)});
        expression_with(11, vals! {"label": "_applied_carryover_balance", "report_line_id": v!(5)});
        let expression = expression_with(
            12,
            vals! {"label": "_carryover_balance", "report_line_id": v!(5), "carryover_target": v!("")},
        );
        let target = block_on(async {
            super::ret_records(
                expression
                    .call("_get_carryover_target_expression", &[Value::Bool(false)], &Object::new())
                    .await?,
                "_get_carryover_target_expression",
            )
        })
        .unwrap();
        assert_eq!(target.ids(), &[Id::Db(11)]);

        // no matching target: UserError
        let expression = expression_with(
            13,
            vals! {"label": "_carryover_unknown", "report_line_id": v!(5), "carryover_target": v!("")},
        );
        let error = block_on(async {
            expression
                .call("_get_carryover_target_expression", &[Value::Bool(false)], &Object::new())
                .await
        });
        let message = error.expect_err("no target expression to pick").to_string();
        assert!(message.contains("Could not determine carryover target automatically"), "{message}");
    }

    #[test]
    fn test_expand_aggregations_cross_report_errors() {
        // account_report.py:920-949: the two cross_report UserErrors, raised
        // before any search
        cached("account.report", 100, vals! {"display_name": "The Report"});
        cached("account.report.line", 1, vals! {"report_id": v!(100)});
        // an invalid cross_report subformula
        let expression = expression_with(
            10,
            vals! {
                "engine": "aggregation",
                "formula": "A.balance",
                "label": "balance",
                "report_line_name": "Line A",
                "report_line_id": v!(1),
                "subformula": "cross_report(",
            },
        );
        let error = block_on(async {
            expression.call("_expand_aggregations", &[], &Object::new()).await
        });
        let message = error.expect_err("invalid cross_report format").to_string();
        assert!(message.contains("The format of the cross report expression is invalid"), "{message}");
        assert!(message.contains("The Report"), "{message}");

        // a cross_report pointing at the report itself
        let expression = expression_with(
            11,
            vals! {
                "engine": "aggregation",
                "formula": "A.balance",
                "label": "balance",
                "report_line_name": "Line A",
                "report_line_id": v!(1),
                "subformula": "cross_report(100)",
            },
        );
        let error = block_on(async {
            expression.call("_expand_aggregations", &[], &Object::new()).await
        });
        let message = error.expect_err("a report cannot cross itself").to_string();
        assert!(message.contains("You cannot use cross report on itself"), "{message}");

        // `no_cross_report_expansion` skips the subformula without an error
        let expression = expression_with(
            12,
            vals! {
                "engine": "aggregation",
                "formula": "A.balance",
                "label": "balance",
                "report_line_name": "Line A",
                "report_line_id": v!(1),
                "subformula": "cross_report(",
            },
        );
        let result = block_on(async {
            super::ret_records(
                expression
                    .call("_expand_aggregations", &[v!(true)], &Object::new())
                    .await?,
                "_expand_aggregations",
            )
        })
        .unwrap();
        assert_eq!(result.ids(), &[Id::Db(12)]);
    }

    #[test]
    fn test_expand_aggregations_keeps_self() {
        // account_report.py:906: the result contains self (the expansion of
        // the dependencies needs a search, i.e. a database)
        let expression = expression_with(
            10,
            vals! {
                "engine": "domain",
                "formula": "[]",
                "label": "balance",
                "report_line_id": v!(1),
            },
        );
        let result = block_on(async {
            super::ret_records(
                expression.call("_expand_aggregations", &[], &Object::new()).await?,
                "_expand_aggregations",
            )
        })
        .unwrap();
        assert_eq!(result.ids(), &[Id::Db(10)]);
    }
}
