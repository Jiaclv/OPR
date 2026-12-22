//! Port of the `AccountReport` methods
//! (`odoo/addons/account/models/account_report.py` lines 234-402), plus the
//! per-field wrappers standing for the `compute=lambda x:
//! x._compute_report_option_filter(...)` fields and the `_select_chart_template`
//! method standing for the `selection=lambda` of `chart_template`
//! (unit account-mdl-account_report).

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};

use super::replace_unworded;
use super::ret_records;

/// The `vals_list` argument of a `@api.model_create_multi` method: a list of
/// dicts (a single dict for backward compatibility, as in Python).
fn vals_list_of(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        Value::Null => Ok(Vec::new()),
        _ => {
            let items = Vec::<Value>::from_value(value)?;
            let mut vals_list = Vec::with_capacity(items.len());
            for item in &items {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
    }
}

/// The per-field wrappers of the option fields: Python declares them with
/// `compute=lambda x: x._compute_report_option_filter(<field>[, <default>])`;
/// the port names one method per field (contract §13) which calls the shared
/// implementation with the bound arguments.
macro_rules! option_compute_method {
    ($name:ident, $field:expr, $default:expr) => {
        odoo_orm::method! {
            /// The `compute=lambda x: x._compute_report_option_filter(...)` of
            /// an option field (see account_report.py:90-232): the shared
            /// implementation with the bound field name and default value.
            pub async fn $name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Params::new(args, kwargs).done()?;
                recs
                    .call("_compute_report_option_filter", &[v!($field), $default], &Object::new())
                    .await?;
                Ok(Ret::None)
            }
        }
    };
}

option_compute_method!(_compute_only_tax_exigible, "only_tax_exigible", v!(false));
option_compute_method!(_compute_allow_foreign_vat, "allow_foreign_vat", v!(false));
option_compute_method!(_compute_default_opening_date_filter, "default_opening_date_filter", v!("previous_month"));
option_compute_method!(_compute_use_fiscal_periods, "use_fiscal_periods", v!(true));
option_compute_method!(_compute_currency_translation, "currency_translation", v!("cta"));
option_compute_method!(_compute_enable_snapshots, "enable_snapshots", v!(false));
option_compute_method!(_compute_filter_multi_company, "filter_multi_company", v!("selector"));
option_compute_method!(_compute_filter_date_range, "filter_date_range", v!(true));
option_compute_method!(_compute_filter_show_draft, "filter_show_draft", v!(true));
option_compute_method!(_compute_filter_unreconciled, "filter_unreconciled", v!(false));
option_compute_method!(_compute_filter_unfold_all, "filter_unfold_all", v!(false));
option_compute_method!(_compute_filter_hide_0_lines, "filter_hide_0_lines", v!("optional"));
option_compute_method!(_compute_filter_period_comparison, "filter_period_comparison", v!(true));
option_compute_method!(_compute_filter_growth_comparison, "filter_growth_comparison", v!(true));
option_compute_method!(_compute_filter_line_comparison, "filter_line_comparison", v!(false));
option_compute_method!(_compute_filter_journals, "filter_journals", v!(false));
option_compute_method!(_compute_filter_hierarchy, "filter_hierarchy", v!("optional"));
option_compute_method!(_compute_filter_account_type, "filter_account_type", v!("disabled"));
option_compute_method!(_compute_filter_partner, "filter_partner", v!(false));
option_compute_method!(_compute_filter_aml_ir_filters, "filter_aml_ir_filters", v!(false));
option_compute_method!(_compute_filter_budgets, "filter_budgets", v!(false));

method! {
    /// `_compute_report_option_filter(self, field_name, default_value=False)`
    /// (account_report.py:234). We don't depend on the different filter fields
    /// on the root report, as we don't want a manual change on it to be
    /// reflected on all the reports using it as their root (would create
    /// confusion). The root report filters are only used as some kind of
    /// default values. When a report is a section, it can also get its default
    /// filter values from its parent composite report. This only happens when
    /// we're sure the report is not used as a section of multiple reports, nor
    /// as a standalone report.
    pub async fn _compute_report_option_filter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let default_value: Value = p.get("default_value", Value::Bool(false))?;
        p.done()?;
        // Reports are sorted in order to first treat the composite reports, in
        // case they need to compute their filters at the same time as their
        // sections (Python sorts by `not x.section_report_ids`)
        let sorted = recs
            .sorted_by(
                |report| async move {
                    let sections = report.recs("section_report_ids").await?;
                    Ok(Value::Bool(sections.is_empty()))
                },
                false,
            )
            .await?;
        for report in sorted.iter() {
            let report_id = report.id()?;
            // `[('context', 'ilike', f"'report_id': {report.id}"), ('tag', '=', 'account_report')]`
            let domain = Value::from_vec([
                Value::from_vec([
                    v!("context"),
                    v!("ilike"),
                    Value::from(format!("'report_id': {}", report_id.to_value().to_string())),
                ]),
                Value::from_vec([v!("tag"), v!("="), v!("account_report")]),
            ]);
            let is_accessible = recs
                .model("ir.actions.client")
                .search_count(&domain, None)
                .await?;
            let is_variant = !report.recs("root_report_id").await?.is_empty();
            let section_main_report_ids = report.recs("section_main_report_ids").await?;
            // prevent updating the filters of a report when being added as a section of a report
            if (is_accessible > 0 || is_variant) && !section_main_report_ids.is_empty() {
                continue;
            }
            let root_report_id = report.recs("root_report_id").await?;
            if !root_report_id.is_empty() {
                let value = root_report_id.get(&field_name).await?;
                report.set(&field_name, value).await?;
            } else if section_main_report_ids.len() == 1 && is_accessible == 0 {
                let value = section_main_report_ids.get(&field_name).await?;
                report.set(&field_name, value).await?;
            } else {
                report.set(&field_name, default_value.clone()).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_default_availability_condition(self)` (account_report.py:254),
    /// `@api.depends('root_report_id', 'country_id')`.
    pub async fn _compute_default_availability_condition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report in recs.iter() {
            let has_root = !report.recs("root_report_id").await?.is_empty();
            let has_country = !report.recs("country_id").await?.is_empty();
            if has_root && has_country {
                report.set("availability_condition", v!("country")).await?;
            } else if !report.get("availability_condition").await?.is_truthy() {
                report.set("availability_condition", v!("always")).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_use_sections(self)` (account_report.py:262),
    /// `@api.depends('section_report_ids')`.
    pub async fn _compute_use_sections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report in recs.iter() {
            let sections = report.recs("section_report_ids").await?;
            report.set("use_sections", Value::Bool(!sections.is_empty())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_user_groupby(self)` (account_report.py:267),
    /// `@api.depends('groupby')`.
    pub async fn _compute_user_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report in recs.iter() {
            // `report.user_groupby = report.user_groupby or report.groupby`
            let user_groupby = report.get("user_groupby").await?;
            let value = if user_groupby.is_truthy() {
                user_groupby
            } else {
                report.get("groupby").await?
            };
            report.set("user_groupby", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_root_report_id(self)` (account_report.py:272),
    /// `@api.constrains('root_report_id')`.
    pub async fn _validate_root_report_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report in recs.iter() {
            let root = report.recs("root_report_id").await?;
            if !root.is_empty() && !root.recs("root_report_id").await?.is_empty() {
                return Err(OdooError::validation(
                    "Only a report without a root report of its own can be selected as root report.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_parent_sequence(self)` (account_report.py:278),
    /// `@api.constrains('line_ids')`.
    pub async fn _validate_parent_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut previous_lines: Option<Records> = None; // self.env['account.report.line']
        let sorted_lines = recs.recs("line_ids").await?.sorted(Some("sequence"), false).await?;
        for line in sorted_lines.iter() {
            let parent = line.recs("parent_id").await?;
            let seen = previous_lines
                .as_ref()
                .is_some_and(|previous| previous.contains(&parent).unwrap_or(false));
            if !parent.is_empty() && !seen {
                let line_name = line.get("name").await?.to_string();
                let parent_name = parent.get("name").await?.to_string();
                return Err(OdooError::validation(format!(
                    "Line \"{line_name}\" defines line \"{parent_name}\" as its parent, but appears \
                     before it in the report. The parent must always come first."
                )));
            }
            previous_lines = Some(match previous_lines {
                Some(previous) => previous.union_one(&line)?,
                None => line.clone(),
            });
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_section_report_ids(self)` (account_report.py:288),
    /// `@api.constrains('section_report_ids')`.
    pub async fn _validate_section_report_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let sections = record.recs("section_report_ids").await?;
            let mut has_sub_sections = false;
            for section in sections.iter() {
                if !section.recs("section_report_ids").await?.is_empty() {
                    has_sub_sections = true;
                    break;
                }
            }
            if has_sub_sections {
                return Err(OdooError::validation(
                    "The sections defined on a report cannot have sections themselves.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_availability_condition(self)` (account_report.py:294),
    /// `@api.constrains('availability_condition', 'country_id')`.
    pub async fn _validate_availability_condition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let condition = record.get("availability_condition").await?;
            if condition == v!("country") && record.recs("country_id").await?.is_empty() {
                return Err(OdooError::validation(
                    "The Availability is set to 'Country Matches' but the field Country is not set.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_availability_condition(self)` (account_report.py:300),
    /// `@api.onchange('availability_condition')`.
    pub async fn _onchange_availability_condition(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            if record.get("availability_condition").await? != v!("country") {
                // `self.country_id = None` — the m2o empty value
                record.set("country_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (account_report.py:305) —
    /// `@api.model_create_multi`. OVERRIDE.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list = vals_list_of(&vals_list_value)?;
        let _ = &vals_list;
        recs.call("_check_no_active_use_in_data_files", &[vals_list_value.clone()], &Object::new())
            .await?;
        // OVERRIDE
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_check_no_active_use_in_data_files(self, vals_list)` (account_report.py:310),
    /// `@api.model`. account.report's active field should never be directly
    /// written to in data files. If someone does that, only the active company
    /// will receive the data, as a company-dependent value in active_selection.
    /// To prevent mistakes (especially with forward-ports), this check is
    /// called in write() and create(), making sure active isn't used in the
    /// provided values when a module is being installed.
    pub async fn _check_no_active_use_in_data_files(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        if let Some(install_filename) = recs.env().context().get("install_filename").filter(|v| v.is_truthy()) {
            if let Some(vals_list) = vals_list.as_slice() {
                for vals in vals_list {
                    if vals.get("active").is_some() {
                        return Err(OdooError::user(format!(
                            "'active' field of account.report shouldn't be directly written to in data files. \
                             Use active_fallback. (Detected while loading {})",
                            install_filename.to_string(),
                        )));
                    }
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (account_report.py:322). OVERRIDE. Changing the
    /// country of a report also creates new tax tags if necessary, or updates
    /// the country of existing tags, if they aren't shared with another report.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        recs.call("_check_no_active_use_in_data_files", &[Value::Object(vals.clone())], &Object::new())
            .await?;

        if let Some(new_country_id) = vals.get("country_id").cloned() {
            let target_country_id = new_country_id.clone();
            let impacted_reports = recs
                .filtered(|x| {
                    let new_country_id = target_country_id.clone();
                    Box::pin(async move {
                        // `x.country_id.id != vals['country_id']`
                        let country = x.recs("country_id").await?;
                        let country_id = match country.ids().first() {
                            Some(id) => id.to_value(),
                            None => Value::Bool(false),
                        };
                        Ok(!country_id.py_eq(&new_country_id))
                    })
                })
                .await?;
            let tax_tags_expressions = impacted_reports
                .recs("line_ids")
                .await?
                .recs("expression_ids")
                .await?
                .filtered(|x| Box::pin(async move { Ok(x.get("engine").await? == v!("tax_tags")) }))
                .await?;

            for expression in tax_tags_expressions.iter() {
                let formula = expression.get("formula").await?;
                let report_country_id = expression
                    .recs("report_line_id")
                    .await?
                    .recs("report_id")
                    .await?
                    .recs("country_id")
                    .await?;
                let tax_tags = ret_records(
                    recs.model("account.account.tag")
                        .call(
                            "_get_tax_tags",
                            &[formula.clone(), super::id_or_false(&report_country_id)?],
                            &Object::new(),
                        )
                        .await?,
                    "account.account.tag._get_tax_tags",
                )?;
                let tag_reports = ret_records(
                    tax_tags.call("_get_related_tax_report_expressions", &[], &Object::new()).await?,
                    "account.account.tag._get_related_tax_report_expressions",
                )?
                .recs("report_line_id")
                .await?
                .recs("report_id")
                .await?;

                if recs.contains(&tag_reports)? {
                    // Only reports in self are using these tags; let's change their country
                    tax_tags.write(vals! {"country_id": new_country_id.clone()}).await?;
                } else {
                    // Another report uses these tags as well; let's keep them and
                    // create new tags in the target country if they don't exist yet.
                    let existing_tax_tags = ret_records(
                        recs.model("account.account.tag")
                            .call("_get_tax_tags", &[formula.clone(), new_country_id.clone()], &Object::new())
                            .await?,
                        "account.account.tag._get_tax_tags",
                    )?;
                    if existing_tax_tags.is_empty() {
                        let tag_vals = super::ret_value(
                            recs.model("account.report.expression")
                                .call("_get_tags_create_vals", &[formula, new_country_id.clone()], &Object::new())
                                .await?,
                            "account.report.expression._get_tags_create_vals",
                        )?;
                        recs.model("account.account.tag").call("create", &[tag_vals], &Object::new()).await?;
                    }
                }
            }
        }

        // OVERRIDE
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `copy(self, default=None)` (account_report.py:348): copy the whole
    /// financial report hierarchy by duplicating each line recursively.
    ///
    /// :param default: Default values.
    /// :return: The copied account.report record.
    pub async fn copy(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let _ = &default;
        let new_reports = ret_records(cx.call_super(recs, args, kwargs).await?, "copy")?;
        // Python: `for old_report, new_report in zip(self, new_reports)`
        for (old_report, new_report) in recs.iter().zip(new_reports.iter()) {
            let mut code_mapping: Vec<(String, String)> = Vec::new();
            let root_lines = old_report
                .recs("line_ids")
                .await?
                .filtered(|x| Box::pin(async move { Ok(x.recs("parent_id").await?.is_empty()) }))
                .await?;
            for line in root_lines.iter() {
                super::line::copy_hierarchy(&line, &new_report, None, &mut code_mapping).await?;
            }

            // Replace line codes by their copy in aggregation formulas
            for expression in new_report
                .recs("line_ids")
                .await?
                .recs("expression_ids")
                .await?
                .iter()
            {
                if expression.get("engine").await? == v!("aggregation") {
                    // Add spaces so that the lookahead/lookbehind of the code
                    // replacements can work (we can't do a | in those)
                    let formula = expression.get("formula").await?;
                    let mut copied_formula = format!(" {} ", formula.to_string());
                    for (old_code, new_code) in &code_mapping {
                        copied_formula = replace_unworded(&copied_formula, old_code, new_code);
                    }
                    // Remove the spaces introduced for lookahead/lookbehind
                    expression.set("formula", copied_formula.trim().to_string()).await?;
                    // Repeat the same logic for the subformula, if it is set.
                    let subformula = expression.get("subformula").await?;
                    if subformula.is_truthy() {
                        let mut copied_subformula = format!(" {} ", subformula.to_string());
                        for (old_code, new_code) in &code_mapping {
                            copied_subformula = replace_unworded(&copied_subformula, old_code, new_code);
                        }
                        expression.set("subformula", copied_subformula.trim().to_string()).await?;
                    }
                }
            }

            // `old_report.column_ids.copy({'report_id': new_report.id})`
            let new_report_id = super::id_or_false(&new_report)?;
            old_report
                .recs("column_ids")
                .await?
                .call("copy", &[Value::Object(vals! {"report_id": new_report_id})], &Object::new())
                .await?;
        }
        Ok(Ret::Records(new_reports))
    }
}

method! {
    /// `_compute_active(self)` (account_report.py:379), `@api.depends_context('company')`,
    /// `@api.depends('active_selection', 'active_fallback')`.
    pub async fn _compute_active(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `record.active = record.active_selection == 'True' if record.active_selection else record.active_fallback`
            let active_selection = record.get("active_selection").await?;
            let active = if active_selection.is_truthy() {
                Value::Bool(active_selection == v!("True"))
            } else {
                record.get("active_fallback").await?
            };
            record.set("active", active).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_active(self, table)` (account_report.py:383):
    /// `SQL("COALESCE(%s = 'True', %s)", table.active_selection,
    /// table.active_fallback)` — the SQL expression of the `active` field
    /// (`compute_sql='_compute_sql_active'`, account_report.py:55).
    pub async fn _compute_sql_active(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let table: Value = p.get("table", Value::Null)?;
        p.done()?;
        let _ = recs;
        let table = odoo_orm::query::TableSQL::from_token(&table)?;
        let sql = SQL::format(
            "COALESCE(%s = 'True', %s)",
            [
                SqlArg::Sql(table.get_field_sql("active_selection").await?),
                SqlArg::Sql(table.get_field_sql("active_fallback").await?),
            ],
        )?;
        Ok(Ret::Value(Value::from(sql.to_string())))
    }
}

method! {
    /// `_inverse_active(self)` (account_report.py:387),
    /// `@api.onchange('active')` in the Python source.
    pub async fn _inverse_active(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // `record.active_selection = str(record.active)` — 'True'/'False'
            let active = record.get("active").await?;
            record.set("active_selection", active.to_string()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_if_no_variant(self)` (account_report.py:392),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_if_no_variant(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if !recs.recs("variant_report_ids").await?.is_empty() {
            return Err(OdooError::user("You can't delete a report that has variants."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (account_report.py:397),
    /// `@api.depends('name', 'country_id')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report in recs.iter() {
            let name = report.get("name").await?;
            if name.is_truthy() {
                let country = report.recs("country_id").await?;
                let display_name = if country.is_empty() {
                    name.to_string()
                } else {
                    format!("{} ({})", name.to_string(), country.get("code").await?.to_string())
                };
                report.set("display_name", display_name).await?;
            } else {
                report.set("display_name", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_select_chart_template(self)` — the port's stand-in for the
    /// `selection=lambda self: self.env['account.chart.template']._select_chart_template()`
    /// of the `chart_template` field (account_report.py:86): the port's
    /// `SelectionSpec::Method` names a method of the model itself.
    pub async fn _select_chart_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let selection = super::ret_value(
            recs.model("account.chart.template").call("_select_chart_template", &[], &Object::new()).await?,
            "account.chart.template._select_chart_template",
        )?;
        Ok(Ret::Value(selection))
    }
}
