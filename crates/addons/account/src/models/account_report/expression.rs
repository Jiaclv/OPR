//! Port of `AccountReportExpression`
//! (`odoo/addons/account/models/account_report.py` lines 662-1036): the
//! `ModelDef` description of `account.report.expression` — meta, fields and
//! method registration (unit account-mdl-account_report). The method bodies
//! live in [`super::expression_methods`].

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

use super::{figure_type_selection, selection_pairs, ENGINE_SELECTION};

/// `class AccountReportExpression(models.Model)` (account_report.py:662): one
/// computation expression of a report line (`_name =
/// 'account.report.expression'`, `_rec_name = 'report_line_name'`).
pub struct AccountReportExpression;

impl ModelDef for AccountReportExpression {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.report.expression")           // _name
            .description("Accounting Report Expression")      // _description
            .rec_name("report_line_name")                     // _rec_name
            // _domain_engine_subformula_required = models.Constraint(...)
            // (account_report.py:717)
            .sql_constraint(SqlConstraint::new(
                "_domain_engine_subformula_required",
                "CHECK(engine != 'domain' OR subformula IS NOT NULL)",
                "Expressions using 'domain' engine should all have a subformula.",
            ))
            // _line_label_uniq = models.Constraint(...) (account_report.py:721)
            .sql_constraint(SqlConstraint::new(
                "_line_label_uniq",
                "UNIQUE(report_line_id,label)",
                "The expression label must be unique per report line.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("report_line_id", "account.report.line")
                .string("Report Line")
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::char("report_line_name").string("Report Line Name").related("report_line_id.name"),
            FieldDef::char("label").string("Label").required(true).copy(true),
            FieldDef::selection("engine", selection_pairs(ENGINE_SELECTION))
                .string("Computation Engine")
                .required(true),
            FieldDef::text("formula").string("Formula").required(true),
            FieldDef::many2one("model_id", "ir.model")
                .string("Model")
                .compute("_compute_model_id")
                .inverse("_inverse_model_id"),
            FieldDef::text("subformula").string("Subformula"),
            FieldDef::selection(
                "date_scope",
                SelectionSpec::Static(vec![
                    ("from_beginning".into(), "From the very start".into()),
                    ("from_fiscalyear".into(), "From the start of the fiscal year".into()),
                    ("to_beginning_of_fiscalyear".into(), "At the beginning of the fiscal year".into()),
                    ("to_beginning_of_period".into(), "At the beginning of the period".into()),
                    ("strict_range".into(), "Strictly on the given dates".into()),
                    ("previous_return_period".into(), "From previous return period".into()),
                ]),
            )
            .string("Date Scope")
            .required(true)
            .default(v!("strict_range")),
            FieldDef::selection("figure_type", figure_type_selection()).string("Figure Type"),
            FieldDef::boolean("green_on_positive")
                .string("Is Growth Good when Positive")
                .default(v!(true)),
            FieldDef::boolean("blank_if_zero").string("Blank if Zero")
                .help("When checked, 0 values will not show when displaying this expression's value."),
            FieldDef::boolean("auditable")
                .string("Auditable")
                .store(true)
                .readonly(false)
                .compute("_compute_auditable"),

            // Carryover fields
            FieldDef::char("carryover_target")
                .string("Carry Over To")
                .help(
                    "Formula in the form line_code.expression_label. This allows setting the target of the carryover for this expression \
                     (on a _carryover_*-labeled expression), in case it is different from the parent line.",
                ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains('carryover_target', 'label')
            Method::new("_check_carryover_target", super::expression_methods::_check_carryover_target)
                .constrains(&["carryover_target", "label"]),
            // @api.constrains('formula')
            Method::new("_check_formula", super::expression_methods::_check_formula).constrains(&["formula"]),
            // @api.depends('engine')
            Method::new("_compute_auditable", super::expression_methods::_compute_auditable).depends(&["engine"]),
            // @api.depends('engine', 'formula')
            Method::new("_compute_model_id", super::expression_methods::_compute_model_id)
                .depends(&["engine", "formula"]),
            // @api.onchange('model_id')
            Method::new("_inverse_model_id", super::expression_methods::_inverse_model_id).onchange(&["model_id"]),
            // @api.onchange('engine')
            Method::new(
                "_set_figure_type_for_reference_engine",
                super::expression_methods::_set_figure_type_for_reference_engine,
            )
            .onchange(&["engine"]),
            // @api.constrains('engine', 'report_line_id')
            Method::new("_validate_engine", super::expression_methods::_validate_engine)
                .constrains(&["engine", "report_line_id"]),
            Method::new("_get_auditable_engines", super::expression_methods::_get_auditable_engines),
            Method::new("_create_tax_tags", super::expression_methods::_create_tax_tags),
            // @api.model_create_multi
            Method::new("create", super::expression_methods::create).create_multi(),
            Method::new("write", super::expression_methods::write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_archive_used_tags", super::expression_methods::_unlink_archive_used_tags)
                .ondelete(false),
            // @api.depends('report_line_name', 'label')
            Method::new("_compute_display_name", super::expression_methods::_compute_display_name)
                .depends(&["report_line_name", "label"]),
            Method::new("_expand_aggregations", super::expression_methods::_expand_aggregations),
            Method::new("_get_aggregation_terms_details", super::expression_methods::_get_aggregation_terms_details),
            Method::new("_get_matching_tags", super::expression_methods::_get_matching_tags),
            // @api.model
            Method::new("_get_tags_create_vals", super::expression_methods::_get_tags_create_vals).model(),
            Method::new("_get_carryover_target_expression", super::expression_methods::_get_carryover_target_expression),
        ]
    }
}
