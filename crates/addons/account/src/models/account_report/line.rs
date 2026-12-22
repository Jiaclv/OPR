//! Port of `AccountReportLine`
//! (`odoo/addons/account/models/account_report.py` lines 405-659): the
//! `account.report.line` model, its formula shortcuts and the hierarchy copy
//! (unit account-mdl-account_report).

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

use super::{DOMAIN_REGEX, id_or_false, into_value, ret_records};
use super::subst_ref_calls;

/// `class AccountReportLine(models.Model)` (account_report.py:405): one line
/// of an accounting report (`_name = 'account.report.line'`).
pub struct AccountReportLine;

impl ModelDef for AccountReportLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.report.line")       // _name
            .description("Accounting Report Line")  // _description
            .order("sequence, id")                  // _order
            // _code_uniq = models.Constraint(...) (account_report.py:463)
            .sql_constraint(SqlConstraint::new(
                "_code_uniq",
                "unique (report_id, code)",
                "A report line with the same code already exists.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").translate(true).required(true).copy(true),
            FieldDef::one2many("expression_ids", "account.report.expression", "report_line_id")
                .string("Expressions"),
            FieldDef::many2one("report_id", "account.report")
                .string("Parent Report")
                .compute("_compute_report_id")
                .store(true)
                .readonly(false)
                .required(true)
                .recursive(true)
                .precompute(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::integer("hierarchy_level")
                .string("Level")
                .compute("_compute_hierarchy_level")
                .store(true)
                .readonly(false)
                .recursive(true)
                .required(true)
                .precompute(true),
            FieldDef::many2one("parent_id", "account.report.line")
                .string("Parent Line")
                .ondelete("set null")
                .index(IndexSpec::BTreeNotNull),
            FieldDef::one2many("children_ids", "account.report.line", "parent_id").string("Child Lines"),
            FieldDef::char("groupby").string("Group By").help(
                "Comma-separated list of fields from account.move.line (Journal Item). When set, this line will generate sublines grouped by those keys.",
            ),
            FieldDef::char("user_groupby")
                .string("User Group By")
                .compute("_compute_user_groupby")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help(
                    "Comma-separated list of fields from account.move.line (Journal Item). When set, this line will generate sublines grouped by those keys.",
                ),
            FieldDef::integer("sequence").string("Sequence"),
            FieldDef::char("code").string("Code").help("Unique identifier for this line."),
            FieldDef::selection(
                "foldability",
                SelectionSpec::Static(vec![
                    ("always_unfolded".into(), "Always Unfolded".into()),
                    ("never_unfolded".into(), "Never Unfolded".into()),
                    ("foldable".into(), "Foldable".into()),
                ]),
            )
            .compute("_compute_foldability")
            .store(true)
            .readonly(false),
            FieldDef::boolean("print_on_new_page")
                .string("Print On New Page")
                .help("When checked this line and everything after it will be printed on a new page."),
            FieldDef::many2one("action_id", "ir.actions.actions")
                .string("Action")
                .help("Setting this field will turn the line into a link, executing the action when clicked."),
            FieldDef::boolean("hide_if_zero").string("Hide if Zero")
                .help("This line and its children will be hidden when all of their columns are 0."),
            FieldDef::char("domain_formula")
                .string("Domain Formula Shortcut")
                .help("Internal field to shorten expression_ids creation for the domain engine")
                .inverse("_inverse_domain_formula")
                .store(false),
            FieldDef::char("account_codes_formula")
                .string("Account Codes Formula Shortcut")
                .help("Internal field to shorten expression_ids creation for the account_codes engine")
                .inverse("_inverse_account_codes_formula")
                .store(false),
            FieldDef::char("aggregation_formula")
                .string("Aggregation Formula Shortcut")
                .help("Internal field to shorten expression_ids creation for the aggregation engine")
                .inverse("_inverse_aggregation_formula")
                .store(false),
            FieldDef::char("external_formula")
                .string("External Formula Shortcut")
                .help("Internal field to shorten expression_ids creation for the external engine")
                .inverse("_inverse_external_formula")
                .store(false),
            FieldDef::selection(
                "horizontal_split_side",
                SelectionSpec::Static(vec![("left".into(), "Left".into()), ("right".into(), "Right".into())]),
            )
            .string("Horizontal Split Side")
            .compute("_compute_horizontal_split_side")
            .readonly(false)
            .store(true)
            .recursive(true),
            FieldDef::char("tax_tags_formula")
                .string("Tax Tags Formula Shortcut")
                .help("Internal field to shorten expression_ids creation for the tax_tags engine")
                .inverse("_inverse_aggregation_tax_formula")
                .store(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('parent_id.hierarchy_level')
            Method::new("_compute_hierarchy_level", _compute_hierarchy_level).depends(&["parent_id.hierarchy_level"]),
            // @api.depends('parent_id.report_id')
            Method::new("_compute_report_id", _compute_report_id).depends(&["parent_id.report_id"]),
            // @api.depends('parent_id.horizontal_split_side')
            Method::new("_compute_horizontal_split_side", _compute_horizontal_split_side)
                .depends(&["parent_id.horizontal_split_side"]),
            // @api.depends('create_date', 'report_id.groupby', 'groupby')
            Method::new("_compute_foldability", _compute_foldability)
                .depends(&["create_date", "report_id.groupby", "groupby"]),
            // @api.depends('groupby', 'expression_ids.engine')
            Method::new("_compute_user_groupby", _compute_user_groupby).depends(&["groupby", "expression_ids.engine"]),
            // @api.onchange('user_groupby')
            Method::new("_onchange_user_groupby", _onchange_user_groupby).onchange(&["user_groupby"]),
            // @api.constrains('parent_id')
            Method::new("_validate_groupby_no_child", _validate_groupby_no_child).constrains(&["parent_id"]),
            // @api.constrains('groupby', 'user_groupby')
            Method::new("_validate_groupby", _validate_groupby).constrains(&["groupby", "user_groupby"]),
            // @api.constrains('parent_id')
            Method::new("_check_parent_line", _check_parent_line).constrains(&["parent_id"]),
            Method::new("_copy_hierarchy", _copy_hierarchy),
            Method::new("_get_copied_code", _get_copied_code),
            Method::new("_inverse_domain_formula", _inverse_domain_formula),
            Method::new("_inverse_aggregation_formula", _inverse_aggregation_formula),
            Method::new("_inverse_aggregation_tax_formula", _inverse_aggregation_tax_formula),
            Method::new("_inverse_account_codes_formula", _inverse_account_codes_formula),
            Method::new("_inverse_external_formula", _inverse_external_formula),
            Method::new("_create_report_expression", _create_report_expression),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_child_expressions", _unlink_child_expressions).ondelete(false),
        ]
    }
}

// ---------------------------------------------------------------------------
// The hierarchy copy (`_copy_hierarchy`), shared with `AccountReport.copy`.
// ---------------------------------------------------------------------------

/// `code_mapping[old_code] = new_code`: insert or update, Python dict
/// semantics (insertion order preserved).
fn map_put(code_mapping: &mut Vec<(String, String)>, key: String, value: String) {
    if let Some(entry) = code_mapping.iter_mut().find(|(k, _)| *k == key) {
        entry.1 = value;
    } else {
        code_mapping.push((key, value));
    }
}

/// `_copy_hierarchy(self, copied_report, parent=None, code_mapping=None)`
/// (account_report.py:532): copy the whole hierarchy from this line by
/// copying each line children recursively and adapting the formulas with the
/// new copied codes. The Rust helper is shared with `AccountReport.copy`,
/// which passes the mutable code mapping directly (a `Value` argument could
/// not be mutated through the dynamic calls).
///
/// :param copied_report: The copy of the report.
/// :param parent: The parent line in the hierarchy (a copy of the original parent line).
/// :param code_mapping: A dictionary keeping track of mapping old_code -> new_code
pub(crate) async fn copy_hierarchy(
    line: &Records,
    copied_report: &Records,
    parent: Option<&Records>,
    code_mapping: &mut Vec<(String, String)>,
) -> OdooResult<()> {
    line.ensure_one()?;

    // `parent and parent.id`
    let parent_id = match parent {
        Some(parent) if !parent.is_empty() => id_or_false(parent)?,
        _ => Value::Bool(false),
    };
    let copied_code = into_value(line.call("_get_copied_code", &[], &Object::new()).await?);
    let copied_report_id = id_or_false(copied_report)?;
    let copied_line = line
        .call(
            "copy",
            &[Value::Object(vals! {
                "report_id": copied_report_id,
                "parent_id": parent_id,
                "code": copied_code,
            })],
            &Object::new(),
        )
        .await?;
    let copied_line = ret_records(copied_line, "account.report.line.copy")?;

    // Keep track of old_code -> new_code in a mutable dict
    let code = line.get("code").await?;
    if code.is_truthy() {
        let copied_code = copied_line.get("code").await?;
        map_put(code_mapping, code.to_string(), copied_code.to_string());
    }

    // Copy children
    for child in line.recs("children_ids").await?.iter() {
        Box::pin(copy_hierarchy(&child, copied_report, Some(&copied_line), code_mapping)).await?;
    }

    // Update aggregation expressions, so that they use the copied lines
    for expression in line.recs("expression_ids").await?.iter() {
        let copied_line_id = id_or_false(&copied_line)?;
        let copy_defaults = vals! {"report_line_id": copied_line_id};
        expression.call("copy", &[Value::Object(copy_defaults)], &Object::new()).await?;
    }
    Ok(())
}

method! {
    /// `_copy_hierarchy(self, copied_report, parent=None, code_mapping=None)`
    /// (account_report.py:532) — the registered form of [`copy_hierarchy`].
    /// The code mapping travels as ids through the dynamic call and cannot be
    /// mutated in place; the report's `copy` uses the Rust helper directly.
    pub async fn _copy_hierarchy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let copied_report_value: Value = p.get("copied_report", Value::Bool(false))?;
        let parent_value: Value = p.opt("parent")?.unwrap_or(Value::Bool(false));
        let code_mapping_value: Value = p.opt("code_mapping")?.unwrap_or(Value::Bool(false));
        p.done()?;
        let copied_report = recs.env().model("account.report").browse(super::ids_of_value(&copied_report_value));
        let parent = recs
            .env()
            .model("account.report.line")
            .browse(super::ids_of_value(&parent_value));
        let mut code_mapping: Vec<(String, String)> = code_mapping_value
            .as_object()
            .map(|mapping| {
                mapping
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        copy_hierarchy(recs, &copied_report, Some(&parent), &mut code_mapping).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_copied_code(self)` (account_report.py:563): look for an unique
    /// copied code.
    ///
    /// :return: an unique code for the copied account.report.line
    pub async fn _get_copied_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let code = recs.get("code").await?;
        if !code.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let mut code = format!("{}_COPY", code.to_string());
        let domain = Value::from_vec([Value::from_vec([v!("code"), v!("="), Value::from(code.clone())])]);
        while recs.search_count(&domain, None).await? > 0 {
            code += "_COPY";
        }
        Ok(Ret::Value(Value::from(code)))
    }
}

// ---------------------------------------------------------------------------
// Compute methods.
// ---------------------------------------------------------------------------

method! {
    /// `_compute_hierarchy_level(self)` (account_report.py:469),
    /// `@api.depends('parent_id.hierarchy_level')`.
    pub async fn _compute_hierarchy_level(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report_line in recs.iter() {
            let parent = report_line.recs("parent_id").await?;
            let hierarchy_level = if !parent.is_empty() {
                let parent_level = parent
                    .get("hierarchy_level")
                    .await?
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("hierarchy_level is not an int"))?;
                let increase_level = if parent_level == 0 { 3 } else { 2 };
                parent_level + increase_level
            } else {
                1
            };
            report_line.set("hierarchy_level", v!(hierarchy_level)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_report_id(self)` (account_report.py:478),
    /// `@api.depends('parent_id.report_id')`.
    pub async fn _compute_report_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report_line in recs.iter() {
            let parent = report_line.recs("parent_id").await?;
            if !parent.is_empty() {
                let parent_report_id = id_or_false(&parent.recs("report_id").await?)?;
                report_line.set("report_id", parent_report_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_horizontal_split_side(self)` (account_report.py:484),
    /// `@api.depends('parent_id.horizontal_split_side')`.
    pub async fn _compute_horizontal_split_side(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report_line in recs.iter() {
            let parent = report_line.recs("parent_id").await?;
            if !parent.is_empty() {
                let split_side = parent.get("horizontal_split_side").await?;
                report_line.set("horizontal_split_side", split_side).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_foldability(self)` (account_report.py:490),
    /// `@api.depends('create_date', 'report_id.groupby', 'groupby')`.
    pub async fn _compute_foldability(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let report = line.recs("report_id").await?;
            // `bool(line.groupby or line.user_groupby or line.report_id.groupby or line.report_id.user_groupby)`
            let report_has_groupby = if report.is_empty() {
                false
            } else {
                report.get("groupby").await?.is_truthy() || report.get("user_groupby").await?.is_truthy()
            };
            let has_groupby = line.get("groupby").await?.is_truthy()
                || line.get("user_groupby").await?.is_truthy()
                || report_has_groupby;
            let expressions = line.recs("expression_ids").await?;
            let mut has_aggregation_or_external = false;
            for expr in expressions.iter() {
                let engine = expr.get("engine").await?;
                if engine == v!("aggregation") || engine == v!("external") {
                    has_aggregation_or_external = true;
                    break;
                }
            }
            let foldability = if !line.recs("children_ids").await?.is_empty() {
                "always_unfolded"
            } else if has_groupby && !has_aggregation_or_external {
                "foldable"
            } else if has_aggregation_or_external {
                "never_unfolded"
            } else {
                "always_unfolded"
            };
            line.set("foldability", v!(foldability)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_user_groupby(self)` (account_report.py:503),
    /// `@api.depends('groupby', 'expression_ids.engine')`.
    pub async fn _compute_user_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report_line in recs.iter() {
            // `if not report_line.id and not report_line.user_groupby`
            let is_new = !report_line.id()?.is_truthy();
            if is_new && !report_line.get("user_groupby").await?.is_truthy() {
                let groupby = report_line.get("groupby").await?;
                report_line.set("user_groupby", groupby).await?;
            }
            // try: report_line._validate_groupby() except UserError: ... —
            // ValidationError is a UserError subclass in Odoo
            if let Err(error) = report_line.call("_validate_groupby", &[], &Object::new()).await {
                if error.is_user_error() {
                    let groupby = report_line.get("groupby").await?;
                    report_line.set("user_groupby", groupby).await?;
                } else {
                    return Err(error);
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Onchange, constraints.
// ---------------------------------------------------------------------------

method! {
    /// `_onchange_user_groupby(self)` (account_report.py:513),
    /// `@api.onchange('user_groupby')`.
    pub async fn _onchange_user_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            if record.get("user_groupby").await?.is_truthy()
                && record.get("foldability").await? == v!("never_unfolded")
            {
                record.set("foldability", v!("foldable")).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_groupby_no_child(self)` (account_report.py:518),
    /// `@api.constrains('parent_id')`.
    pub async fn _validate_groupby_no_child(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for report_line in recs.iter() {
            let parent = report_line.recs("parent_id").await?;
            let parent_has_groupby = !parent.is_empty()
                && (parent.get("groupby").await?.is_truthy() || parent.get("user_groupby").await?.is_truthy());
            if parent_has_groupby {
                let parent_name = parent.get("name").await?.to_string();
                return Err(OdooError::validation(format!(
                    "A line cannot have both children and a groupby value (line '{parent_name}')."
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_groupby(self)` (account_report.py:524),
    /// `@api.constrains('groupby', 'user_groupby')`.
    pub async fn _validate_groupby(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.recs("expression_ids").await?.call("_validate_engine", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_parent_line(self)` (account_report.py:528),
    /// `@api.constrains('parent_id')`.
    pub async fn _check_parent_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for line in recs.iter() {
            let parent = line.recs("parent_id").await?;
            // `x.parent_id == x`: same model, same id
            let is_self = match (parent.ids().first(), line.ids().first()) {
                (Some(parent_id), Some(own_id)) => parent_id == own_id,
                _ => false,
            };
            if is_self {
                let name = line.get("name").await?.to_string();
                return Err(OdooError::validation(format!(
                    "Line \"{name}\" defines itself as its parent."
                )));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The formula shortcuts and the expression creation.
// ---------------------------------------------------------------------------

method! {
    /// `_inverse_domain_formula(self)` (account_report.py:576).
    pub async fn _inverse_domain_formula(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_create_report_expression", &[v!("domain")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_aggregation_formula(self)` (account_report.py:579).
    pub async fn _inverse_aggregation_formula(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_create_report_expression", &[v!("aggregation")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_aggregation_tax_formula(self)` (account_report.py:582).
    pub async fn _inverse_aggregation_tax_formula(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_create_report_expression", &[v!("tax_tags")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_account_codes_formula(self)` (account_report.py:585).
    pub async fn _inverse_account_codes_formula(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_create_report_expression", &[v!("account_codes")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_external_formula(self)` (account_report.py:588).
    pub async fn _inverse_external_formula(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_create_report_expression", &[v!("external")], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_report_expression(self, engine)` (account_report.py:591):
    /// create account.report.expression for each report line based on the
    /// formula provided to each engine-related field. This makes xmls a bit
    /// shorter.
    pub async fn _create_report_expression(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let engine: String = p.get("engine", String::new())?;
        p.done()?;
        let mut vals_list: Vec<Object> = Vec::new();
        // xml_ids = self.expression_ids.filtered(lambda exp: exp.label == 'balance').get_external_id()
        let balance_expressions = recs
            .recs("expression_ids")
            .await?
            .filtered(|exp| Box::pin(async move { Ok(exp.get("label").await? == v!("balance")) }))
            .await?;
        let xml_ids: std::collections::HashMap<Id, String> = balance_expressions
            .get_external_id()
            .await?
            .into_iter()
            .collect();
        for report_line in recs.iter() {
            let domain_formula = report_line.get("domain_formula").await?;
            let account_codes_formula = report_line.get("account_codes_formula").await?;
            let aggregation_formula = report_line.get("aggregation_formula").await?;
            let external_formula = report_line.get("external_formula").await?;
            let tax_tags_formula = report_line.get("tax_tags_formula").await?;
            let (mut subformula, mut formula): (Value, Value);
            let mut figure_type: Option<Value> = None;
            if engine == "domain" && domain_formula.is_truthy() {
                // subformula, formula = DOMAIN_REGEX.match(report_line.domain_formula or '').groups()
                let captures = DOMAIN_REGEX
                    .captures(domain_formula.as_str().unwrap_or_default())
                    .ok_or_else(|| OdooError::internal("'NoneType' object has no attribute 'groups'"))?;
                subformula = Value::Null;
                // Resolve the calls to ref(), to mimic the fact those formulas
                // are normally given with an eval="..." in XML
                formula = Value::from(subst_ref_calls(recs, &captures[2]).await?);
            } else if engine == "account_codes" && account_codes_formula.is_truthy() {
                subformula = Value::Null;
                formula = account_codes_formula.clone();
            } else if engine == "aggregation" && aggregation_formula.is_truthy() {
                subformula = Value::Null;
                formula = aggregation_formula.clone();
            } else if engine == "external" && external_formula.is_truthy() {
                subformula = v!("editable");
                formula = v!("most_recent");
                if external_formula == v!("percentage") {
                    subformula = v!("editable;rounding=0");
                } else if external_formula == v!("monetary") {
                    formula = v!("sum");
                }
                figure_type = Some(external_formula.clone());
            } else if engine == "tax_tags" && tax_tags_formula.is_truthy() {
                subformula = Value::Null;
                formula = tax_tags_formula.clone();
            } else {
                // If we want to replace a formula shortcut with a full-syntax
                // expression, we need to make the formula field falsy. We can't
                // simply remove it from the xml because it won't be updated. If
                // the formula field is falsy, we need to remove the expression
                // that it generated
                let engine_for_filter = engine.clone();
                report_line
                    .recs("expression_ids")
                    .await?
                    .filtered(|exp| {
                        let engine = engine_for_filter.clone();
                        let xml_ids = xml_ids.clone();
                        Box::pin(async move {
                            let has_xml_id = exp
                                .id()
                                .ok()
                                .and_then(|id| xml_ids.get(&id).map(|xml_id| !xml_id.is_empty()))
                                .unwrap_or(false);
                            Ok(exp.get("engine").await? == v!(engine)
                                && exp.get("label").await? == v!("balance")
                                && !has_xml_id)
                        })
                    })
                    .await?
                    .unlink()
                    .await?;
                continue;
            }

            // `formula.lstrip(' \t\n')` — Avoid IndentationError in evals
            let formula = Value::from(
                formula
                    .to_string()
                    .trim_start_matches([' ', '\t', '\n'])
                    .to_string(),
            );
            let report_line_id = id_or_false(&report_line)?;
            let mut vals = vals! {
                "report_line_id": report_line_id,
                "label": "balance",
                "engine": engine.clone(),
                "formula": formula,
                "subformula": subformula,
            };
            if engine == "external" && external_formula.is_truthy() {
                vals.insert("figure_type".to_string(), figure_type.unwrap_or(Value::Bool(false)));
            }

            let expression_ids = report_line.recs("expression_ids").await?;
            if !expression_ids.is_empty() {
                // expressions already exists, update the first expression with
                // the right engine since syntactic sugar aren't meant to be
                // used with multiple expressions
                for expression in expression_ids.iter() {
                    if expression.get("label").await? == v!("balance") {
                        // If we had a 'balance' expression coming from the xml
                        // and are using a formula shortcut on top of it, we
                        // expect the shortcut to replace the original
                        // expression. The full declaration should also be
                        // removed from the data file, leading to the ORM
                        // deleting it automatically.
                        let has_xml_id = expression
                            .id()
                            .ok()
                            .and_then(|id| xml_ids.get(&id).map(|xml_id| !xml_id.is_empty()))
                            .unwrap_or(false);
                        if has_xml_id {
                            expression.unlink().await?;
                            vals_list.push(vals);
                        } else {
                            expression.write(vals).await?;
                        }
                        break;
                    }
                }
            } else {
                // else prepare batch creation
                vals_list.push(vals);
            }
        }

        if !vals_list.is_empty() {
            recs.model("account.report.expression").create(vals_list).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_child_expressions(self)` (account_report.py:652),
    /// `@api.ondelete(at_uninstall=False)`. We explicitly unlink child
    /// expressions. This is necessary even if there is an
    /// ondelete='cascade' on it, because the @api.ondelete method
    /// _unlink_archive_used_tags is not automatically called if the parent
    /// model is deleted.
    pub async fn _unlink_child_expressions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.recs("expression_ids").await?.unlink().await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::super::test_fixture::{block_on, cached, recs_of};
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = AccountReportLine;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.report.line"));
        assert_eq!(meta.description.as_deref(), Some("Accounting Report Line"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        // `_code_uniq = models.Constraint(...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_code_uniq");
        assert_eq!(meta.sql_constraints[0].definition, "unique (report_id, code)");
        assert_eq!(meta.sql_constraints[0].message, "A report line with the same code already exists.");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = AccountReportLine.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "expression_ids", "report_id", "hierarchy_level", "parent_id", "children_ids",
                "groupby", "user_groupby", "sequence", "code", "foldability", "print_on_new_page",
                "action_id", "hide_if_zero", "domain_formula", "account_codes_formula",
                "aggregation_formula", "external_formula", "horizontal_split_side", "tax_tags_formula",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // report_id: compute, store, editable, required, recursive, precompute,
        // index, ondelete='cascade'
        let report_id = field_of("report_id");
        assert_eq!(report_id.comodel(), Some("account.report"));
        assert_eq!(report_id.required, Some(true));
        assert_eq!(report_id.recursive, Some(true));
        assert_eq!(report_id.precompute, Some(true));
        let odoo_orm::fields::FieldArgs::Many2one { ondelete: report_ondelete, .. } = &report_id.args
        else {
            panic!("report_id is a many2one");
        };
        assert_eq!(report_ondelete.as_deref(), Some("cascade"));
        // parent_id: ondelete='set null', btree_not_null index
        let parent_id = field_of("parent_id");
        let odoo_orm::fields::FieldArgs::Many2one { ondelete: parent_ondelete, .. } = &parent_id.args
        else {
            panic!("parent_id is a many2one");
        };
        assert_eq!(parent_ondelete.as_deref(), Some("set null"));
        assert_eq!(parent_id.index, Some(IndexSpec::BTreeNotNull));
        // the formula shortcuts are store=False with their inverses
        for fname in ["domain_formula", "account_codes_formula", "aggregation_formula", "external_formula", "tax_tags_formula"] {
            let field = field_of(fname);
            assert_eq!(field.store, Some(false), "{fname}");
            assert!(field.inverse.is_some(), "{fname}");
        }
        assert_eq!(field_of("domain_formula").inverse.as_ref().and_then(|i| i.as_name()), Some("_inverse_domain_formula"));
        assert_eq!(field_of("tax_tags_formula").inverse.as_ref().and_then(|i| i.as_name()), Some("_inverse_aggregation_tax_formula"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = AccountReportLine.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_hierarchy_level", "_compute_report_id", "_compute_horizontal_split_side",
                "_compute_foldability", "_compute_user_groupby", "_onchange_user_groupby",
                "_validate_groupby_no_child", "_validate_groupby", "_check_parent_line",
                "_copy_hierarchy", "_get_copied_code", "_inverse_domain_formula",
                "_inverse_aggregation_formula", "_inverse_aggregation_tax_formula",
                "_inverse_account_codes_formula", "_inverse_external_formula",
                "_create_report_expression", "_unlink_child_expressions",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert_eq!(
            flags_of("_compute_hierarchy_level").depends,
            vec!["parent_id.hierarchy_level".to_string()],
        );
        assert_eq!(
            flags_of("_compute_foldability").depends,
            vec!["create_date".to_string(), "report_id.groupby".to_string(), "groupby".to_string()],
        );
        assert_eq!(flags_of("_onchange_user_groupby").onchange, vec!["user_groupby"]);
        assert_eq!(flags_of("_validate_groupby").constrains, vec!["groupby", "user_groupby"]);
        assert_eq!(flags_of("_check_parent_line").constrains, vec!["parent_id"]);
        assert_eq!(
            flags_of("_unlink_child_expressions").ondelete.map(|flag| flag.at_uninstall),
            Some(false),
        );
    }

    /// A line with the given values in the cache, on a report with the given
    /// values.
    fn line_with(line_id: i64, line_values: Object, report_id: i64, report_values: Object) -> Records {
        let _ = cached("account.report", report_id, report_values);
        cached("account.report.line", line_id, line_values)
    }

    #[test]
    fn test_compute_hierarchy_level() {
        // account_report.py:469-475
        let line = line_with(
            1,
            vals! {"parent_id": v!(2)},
            10,
            Object::new(),
        );
        let parent = cached("account.report.line", 2, vals! {"hierarchy_level": 4});
        let _ = parent;
        block_on(async {
            line.call("_compute_hierarchy_level", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("hierarchy_level").await.unwrap(), v!(6)); // 4 + 2
        });
        // `3 if parent.hierarchy_level == 0 else 2`
        let line = line_with(3, vals! {"parent_id": v!(2)}, 10, Object::new());
        cached("account.report.line", 2, vals! {"hierarchy_level": 0});
        block_on(async {
            line.call("_compute_hierarchy_level", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("hierarchy_level").await.unwrap(), v!(3)); // 0 + 3
        });
        // no parent: level 1
        let line = line_with(4, vals! {"parent_id": v!(false)}, 10, Object::new());
        block_on(async {
            line.call("_compute_hierarchy_level", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("hierarchy_level").await.unwrap(), v!(1));
        });
    }

    #[test]
    fn test_compute_report_id_and_split_side_from_parent() {
        // account_report.py:478-487
        cached("account.report", 10, Object::new());
        cached("account.report", 20, Object::new());
        cached("account.report.line", 2, vals! {"report_id": v!(20), "horizontal_split_side": "left"});
        let line = cached("account.report.line", 1, vals! {"parent_id": v!(2)});
        block_on(async {
            line.call("_compute_report_id", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("report_id").await.unwrap(), v!(20));
            line.call("_compute_horizontal_split_side", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("horizontal_split_side").await.unwrap(), v!("left"));
        });
    }

    #[test]
    fn test_compute_foldability() {
        // account_report.py:490-500 — one line id per case: the o2m cache
        // values of a re-cached record cannot be cleared through
        // `update_cache`
        let report_values = |groupby: Value| vals! {"groupby": groupby, "user_groupby": v!("")};
        let make = |line_id: i64, line_values: Object, expressions: Vec<(&str, i64)>| {
            let report = cached("account.report", 10, report_values(v!("")));
            let _ = report;
            for (engine, expr_id) in &expressions {
                cached(
                    "account.report.expression",
                    *expr_id,
                    vals! {"engine": *engine, "label": "balance", "report_line_id": v!(line_id)},
                );
            }
            let mut values = Object::new();
            // the fields the compute reads and the case may not name; the x2m
            // empty values are `false`, which `convert_to_cache` takes as an
            // empty list without reading the current value back
            values.insert("report_id".to_string(), v!(10));
            values.insert("children_ids".to_string(), Value::Bool(false));
            values.insert("groupby".to_string(), v!(""));
            values.insert("user_groupby".to_string(), v!(""));
            for (key, value) in line_values {
                values.insert(key, value);
            }
            values.insert(
                "expression_ids".to_string(),
                if expressions.is_empty() {
                    Value::Bool(false)
                } else {
                    Value::from_vec(expressions.iter().map(|(_, id)| Value::Int(*id)).collect::<Vec<_>>())
                },
            );
            cached("account.report.line", line_id, values)
        };
        // children: always unfolded
        let line = make(1, vals! {"children_ids": v!([5])}, vec![]);
        block_on(async {
            line.call("_compute_foldability", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("foldability").await.unwrap(), v!("always_unfolded"));
        });
        // groupby without aggregation/external expressions: foldable
        let line = make(2, vals! {"groupby": v!("partner_id")}, vec![("domain", 11)]);
        block_on(async {
            line.call("_compute_foldability", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("foldability").await.unwrap(), v!("foldable"));
        });
        // an aggregation expression: never unfolded (even with a groupby)
        let line = make(3, vals! {"groupby": v!("partner_id")}, vec![("aggregation", 12)]);
        block_on(async {
            line.call("_compute_foldability", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("foldability").await.unwrap(), v!("never_unfolded"));
        });
        // neither groupby nor aggregation: always unfolded
        let line = make(4, vals! {}, vec![("domain", 13)]);
        block_on(async {
            line.call("_compute_foldability", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("foldability").await.unwrap(), v!("always_unfolded"));
        });
    }

    #[test]
    fn test_compute_user_groupby_resets_on_validation_error() {
        // account_report.py:503-510: a line with an external expression and a
        // groupby fails _validate_engine (a ValidationError, caught as a
        // UserError subclass), the groupby is then reset.
        cached("account.report.expression", 21, vals! {"engine": "external", "report_line_id": v!(1)});
        let line = cached(
            "account.report.line",
            1,
            vals! {
                "groupby": v!("partner_id"),
                "user_groupby": v!("partner_id"),
                "expression_ids": v!([21]),
            },
        );
        block_on(async {
            line.call("_compute_user_groupby", &[], &Object::new()).await.unwrap();
            assert_eq!(line.get("user_groupby").await.unwrap(), v!("partner_id"));
        });
        let line = cached(
            "account.report.line",
            2,
            vals! {
                "groupby": v!("partner_id"),
                "user_groupby": v!(""),
                "expression_ids": v!([21]),
            },
        );
        block_on(async {
            line.call("_compute_user_groupby", &[], &Object::new()).await.unwrap();
            // the validation error resets the user groupby to the groupby
            assert_eq!(line.get("user_groupby").await.unwrap(), v!("partner_id"));
        });
    }

    #[test]
    fn test_check_parent_line_and_validate_groupby_no_child() {
        // account_report.py:518-530
        let line = cached("account.report.line", 1, vals! {"name": "Line", "parent_id": v!(1)});
        let error = block_on(async { line.call("_check_parent_line", &[], &Object::new()).await });
        assert!(error.is_err());
        assert!(error.err().unwrap().to_string().contains("defines itself as its parent"));

        // a parent with a groupby cannot have children
        cached("account.report.line", 3, vals! {"name": "Parent", "groupby": v!("partner_id")});
        let line = cached("account.report.line", 4, vals! {"name": "Child", "parent_id": v!(3)});
        let error = block_on(async { line.call("_validate_groupby_no_child", &[], &Object::new()).await });
        assert!(error.is_err());
        assert!(error.err().unwrap().to_string().contains("cannot have both children and a groupby value (line 'Parent')"));

        // a parent without groupby is fine
        cached("account.report.line", 5, vals! {"name": "Parent 2", "groupby": v!(""), "user_groupby": v!("")});
        let line = cached("account.report.line", 6, vals! {"name": "Child 2", "parent_id": v!(5)});
        let result = block_on(async { line.call("_validate_groupby_no_child", &[], &Object::new()).await });
        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn test_get_copied_code_without_code() {
        // account_report.py:563-574: no code → False (the `_COPY` loop needs a
        // search, i.e. a database)
        let line = cached("account.report.line", 1, vals! {"code": v!("")});
        let copied = block_on(async {
            super::into_value(line.call("_get_copied_code", &[], &Object::new()).await.unwrap())
        });
        assert_eq!(copied, Value::Bool(false));
    }

    #[test]
    fn test_fixture_models_are_available() {
        let recs = recs_of("account.report.line");
        assert_eq!(recs.model_name(), "account.report.line");
        let recs = recs_of("account.report.expression");
        assert_eq!(recs.model_name(), "account.report.expression");
    }
}
