//! Port of `AccountReport`
//! (`odoo/addons/account/models/account_report.py` lines 46-402): the
//! `ModelDef` description of `account.report` — meta, fields and method
//! registration (unit account-mdl-account_report). The method bodies live in
//! [`super::report_methods`].
//!
//! The Python `compute=lambda x: x._compute_report_option_filter(...)` of the
//! option fields becomes one `_compute_<field>` method per field (the port's
//! `MethodSpec` names a model method); the `selection=lambda self: ...` of
//! `chart_template` becomes the `_select_chart_template` method — both are
//! registered here and delegated to from the bodies (see the status file).

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec, MethodSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;

use super::selection_pairs;

/// The `selection` of `default_opening_date_filter` (account_report.py:108-124).
static DEFAULT_OPENING_DATE_FILTER_SELECTION: &[(&str, &str)] = &[
    ("this_year", "This Year"),
    ("this_quarter", "This Quarter"),
    ("this_month", "This Month"),
    ("today", "Today"),
    ("previous_month", "Last Month"),
    ("previous_quarter", "Last Quarter"),
    ("previous_year", "Last Year"),
    ("this_return_period", "This Return Period"),
    ("previous_return_period", "Last Return Period"),
];

/// `class AccountReport(models.Model)` (account_report.py:46): the accounting
/// reports (`_name = 'account.report'`) and their options, filters and
/// variants.
pub struct AccountReport;

/// `ModelMeta::new("account.report")` with `_description` and `_order`.
fn report_meta() -> ModelMeta {
    ModelMeta::new("account.report") // _name
        .description("Accounting Report") // _description
        .order("sequence, id") // _order
}

/// The compute `MethodSpec` of the `_compute_report_option_filter` wrappers:
/// one `_compute_<field>` method per option field.
fn option_compute(fname: &'static str) -> MethodSpec {
    MethodSpec::Name(option_compute_method_name(fname))
}

/// The name of the wrapper method of an option field.
pub(crate) fn option_compute_method_name(fname: &str) -> &'static str {
    // the callers pass the Python field names of this file only
    match fname {
        "only_tax_exigible" => "_compute_only_tax_exigible",
        "allow_foreign_vat" => "_compute_allow_foreign_vat",
        "default_opening_date_filter" => "_compute_default_opening_date_filter",
        "use_fiscal_periods" => "_compute_use_fiscal_periods",
        "currency_translation" => "_compute_currency_translation",
        "enable_snapshots" => "_compute_enable_snapshots",
        "filter_multi_company" => "_compute_filter_multi_company",
        "filter_date_range" => "_compute_filter_date_range",
        "filter_show_draft" => "_compute_filter_show_draft",
        "filter_unreconciled" => "_compute_filter_unreconciled",
        "filter_unfold_all" => "_compute_filter_unfold_all",
        "filter_hide_0_lines" => "_compute_filter_hide_0_lines",
        "filter_period_comparison" => "_compute_filter_period_comparison",
        "filter_growth_comparison" => "_compute_filter_growth_comparison",
        "filter_line_comparison" => "_compute_filter_line_comparison",
        "filter_journals" => "_compute_filter_journals",
        "filter_hierarchy" => "_compute_filter_hierarchy",
        "filter_account_type" => "_compute_filter_account_type",
        "filter_partner" => "_compute_filter_partner",
        "filter_aml_ir_filters" => "_compute_filter_aml_ir_filters",
        "filter_budgets" => "_compute_filter_budgets",
        _ => "_compute_report_option_filter",
    }
}

impl ModelDef for AccountReport {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        report_meta()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // == CORE (account_report.py:51-148) ==
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::integer("sequence").string("Sequence"),
            // `compute_sudo=False` (account_report.py:55)
            FieldDef::boolean("active")
                .compute("_compute_active")
                .compute_sql("_compute_sql_active")
                .inverse("_inverse_active")
                .compute_sudo(false),
            FieldDef::boolean("active_fallback").default(v!(true)),
            // In this case we need a selection field because in DB a False
            // boolean is just not set; we need a differentiation of Null and False
            FieldDef::selection(
                "active_selection",
                selection_pairs(&[("False", "False"), ("True", "True")]),
            )
            .company_dependent(),
            FieldDef::one2many("line_ids", "account.report.line", "report_id").string("Lines"),
            FieldDef::char("groupby").string("Group By").help(
                "Comma-separated list of fields from account.move.line (Journal Item). \
                 When set, this report will have report lines generating sublines grouped by those keys except when specified on the report line.",
            ),
            FieldDef::char("user_groupby")
                .string("User Group By")
                .compute("_compute_user_groupby")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help(
                    "Comma-separated list of fields from account.move.line (Journal Item). \
                     When set, the report lines will generate sublines grouped by those keys except when specified on the report line.",
                ),
            FieldDef::one2many("column_ids", "account.report.column", "report_id").string("Columns"),
            FieldDef::many2one("root_report_id", "account.report")
                .string("Root Report")
                .index(IndexSpec::BTreeNotNull)
                .help("The report this report is a variant of."),
            FieldDef::one2many("variant_report_ids", "account.report", "root_report_id").string("Variants"),
            FieldDef::many2many(
                "section_report_ids",
                "account.report",
                "account_report_section_rel",
                "main_report_id",
                "sub_report_id",
            )
            .string("Sections"),
            FieldDef::many2many(
                "section_main_report_ids",
                "account.report",
                "account_report_section_rel",
                "sub_report_id",
                "main_report_id",
            )
            .string("Section Of"),
            FieldDef::boolean("use_sections")
                .string("Composite Report")
                .compute("_compute_use_sections")
                .store(true)
                .readonly(false)
                .help("Create a structured report with multiple sections for convenient navigation and simultaneous printing."),
            // `selection=lambda self: self.env['account.chart.template']._select_chart_template()`
            // (account_report.py:86) — the lambda becomes the
            // `_select_chart_template` method of this model.
            FieldDef::selection("chart_template", SelectionSpec::Method("_select_chart_template"))
                .string("Chart of Accounts"),
            FieldDef::many2one("country_id", "res.country").string("Country"),
            FieldDef::boolean("only_tax_exigible")
                .string("Only Tax Exigible Lines")
                .compute(option_compute("only_tax_exigible"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::selection(
                "availability_condition",
                selection_pairs(&[
                    ("country", "Country Matches"),
                    ("coa", "Chart of Accounts Matches"),
                    ("always", "Always"),
                    ("consolidation", "Consolidation"),
                ]),
            )
            .string("Availability")
            .compute("_compute_default_availability_condition")
            .readonly(false)
            .store(true),
            FieldDef::integer("load_more_limit").string("Load More Limit").default(v!(500)),
            FieldDef::boolean("search_bar").string("Search Bar"),
            FieldDef::selection(
                "integer_rounding",
                selection_pairs(&[("HALF-UP", "Nearest"), ("UP", "Up"), ("DOWN", "Down")]),
            )
            .string("Integer Rounding"),
            FieldDef::boolean("allow_foreign_vat")
                .string("Allow Foreign Tax ID")
                .compute(option_compute("allow_foreign_vat"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::selection("default_opening_date_filter", selection_pairs(DEFAULT_OPENING_DATE_FILTER_SELECTION))
                .string("Default Opening")
                .compute(option_compute("default_opening_date_filter"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("use_fiscal_periods")
                .string("Fiscal Periods")
                .compute(option_compute("use_fiscal_periods"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::selection(
                "currency_translation",
                selection_pairs(&[
                    ("current", "Use the most recent rate at the date of the report"),
                    ("cta", "Use CTA"),
                ]),
            )
            .string("Currency Translation")
            .compute(option_compute("currency_translation"))
            .precompute(true)
            .readonly(false)
            .store(true)
            .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("enable_snapshots")
                .string("Enable Snapshots")
                .compute(option_compute("enable_snapshots"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            // == FILTERS (account_report.py:150-232) ==
            // Those fields control the display of menus on the report
            FieldDef::selection(
                "filter_multi_company",
                selection_pairs(&[("selector", "Use Company Selector"), ("tax_units", "Use Tax Units")]),
            )
            .string("Multi-Company")
            .compute(option_compute("filter_multi_company"))
            .readonly(false)
            .precompute(true)
            .store(true)
            .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_date_range")
                .string("Date Range")
                .compute(option_compute("filter_date_range"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_show_draft")
                .string("Draft Entries")
                .compute(option_compute("filter_show_draft"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_unreconciled")
                .string("Unreconciled Entries")
                .compute(option_compute("filter_unreconciled"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_unfold_all")
                .string("Unfold All")
                .compute(option_compute("filter_unfold_all"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::selection(
                "filter_hide_0_lines",
                selection_pairs(&[("by_default", "Enabled by Default"), ("optional", "Optional"), ("never", "Never")]),
            )
            .string("Hide lines at 0")
            .compute(option_compute("filter_hide_0_lines"))
            .precompute(true)
            .readonly(false)
            .store(true)
            .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_period_comparison")
                .string("Period Comparison")
                .compute(option_compute("filter_period_comparison"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_growth_comparison")
                .string("Growth Comparison")
                .compute(option_compute("filter_growth_comparison"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_line_comparison")
                .string("Report Line Comparison")
                .compute(option_compute("filter_line_comparison"))
                .precompute(true)
                .readonly(false)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_journals")
                .string("Journals")
                .compute(option_compute("filter_journals"))
                .readonly(false)
                .precompute(true)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::selection(
                "filter_hierarchy",
                selection_pairs(&[("by_default", "Enabled by Default"), ("optional", "Optional"), ("never", "Never")]),
            )
            .string("Account Parents")
            .compute(option_compute("filter_hierarchy"))
            .readonly(false)
            .precompute(true)
            .store(true)
            .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::selection(
                "filter_account_type",
                selection_pairs(&[
                    ("both", "Payable and receivable"),
                    ("payable", "Payable"),
                    ("receivable", "Receivable"),
                    ("disabled", "Disabled"),
                ]),
            )
            .string("Account Types")
            .compute(option_compute("filter_account_type"))
            .readonly(false)
            .precompute(true)
            .store(true)
            .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_partner")
                .string("Partners")
                .compute(option_compute("filter_partner"))
                .readonly(false)
                .precompute(true)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_aml_ir_filters")
                .string("Favorite Filters")
                .help("If activated, user-defined filters on journal items can be selected on this report")
                .compute(option_compute("filter_aml_ir_filters"))
                .readonly(false)
                .precompute(true)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
            FieldDef::boolean("filter_budgets")
                .string("Budgets")
                .compute(option_compute("filter_budgets"))
                .readonly(false)
                .precompute(true)
                .store(true)
                .depends(&["root_report_id", "section_main_report_ids"]),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // The `_compute_report_option_filter` field lambdas: one wrapper
            // per option field, in field order (account_report.py:90-232).
            Method::new("_compute_only_tax_exigible", super::report_methods::_compute_only_tax_exigible)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_allow_foreign_vat", super::report_methods::_compute_allow_foreign_vat)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new(
                "_compute_default_opening_date_filter",
                super::report_methods::_compute_default_opening_date_filter,
            )
            .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_use_fiscal_periods", super::report_methods::_compute_use_fiscal_periods)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_currency_translation", super::report_methods::_compute_currency_translation)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_enable_snapshots", super::report_methods::_compute_enable_snapshots)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_multi_company", super::report_methods::_compute_filter_multi_company)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_date_range", super::report_methods::_compute_filter_date_range)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_show_draft", super::report_methods::_compute_filter_show_draft)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_unreconciled", super::report_methods::_compute_filter_unreconciled)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_unfold_all", super::report_methods::_compute_filter_unfold_all)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_hide_0_lines", super::report_methods::_compute_filter_hide_0_lines)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new(
                "_compute_filter_period_comparison",
                super::report_methods::_compute_filter_period_comparison,
            )
            .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new(
                "_compute_filter_growth_comparison",
                super::report_methods::_compute_filter_growth_comparison,
            )
            .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_line_comparison", super::report_methods::_compute_filter_line_comparison)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_journals", super::report_methods::_compute_filter_journals)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_hierarchy", super::report_methods::_compute_filter_hierarchy)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_account_type", super::report_methods::_compute_filter_account_type)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_partner", super::report_methods::_compute_filter_partner)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_aml_ir_filters", super::report_methods::_compute_filter_aml_ir_filters)
                .depends(&["root_report_id", "section_main_report_ids"]),
            Method::new("_compute_filter_budgets", super::report_methods::_compute_filter_budgets)
                .depends(&["root_report_id", "section_main_report_ids"]),
            // == the methods of the Python class, in source order ==
            // We don't depend on the different filter fields of the root
            // report: they are only used as some kind of default values.
            Method::new("_compute_report_option_filter", super::report_methods::_compute_report_option_filter),
            Method::new(
                "_compute_default_availability_condition",
                super::report_methods::_compute_default_availability_condition,
            )
            .depends(&["root_report_id", "country_id"]),
            Method::new("_compute_use_sections", super::report_methods::_compute_use_sections)
                .depends(&["section_report_ids"]),
            Method::new("_compute_user_groupby", super::report_methods::_compute_user_groupby).depends(&["groupby"]),
            Method::new("_validate_root_report_id", super::report_methods::_validate_root_report_id)
                .constrains(&["root_report_id"]),
            Method::new("_validate_parent_sequence", super::report_methods::_validate_parent_sequence)
                .constrains(&["line_ids"]),
            Method::new("_validate_section_report_ids", super::report_methods::_validate_section_report_ids)
                .constrains(&["section_report_ids"]),
            Method::new("_validate_availability_condition", super::report_methods::_validate_availability_condition)
                .constrains(&["availability_condition", "country_id"]),
            Method::new("_onchange_availability_condition", super::report_methods::_onchange_availability_condition)
                .onchange(&["availability_condition"]),
            Method::new("create", super::report_methods::create).create_multi(),
            Method::new("_check_no_active_use_in_data_files", super::report_methods::_check_no_active_use_in_data_files)
                .model(),
            Method::new("write", super::report_methods::write),
            Method::new("copy", super::report_methods::copy),
            Method::new("_select_chart_template", super::report_methods::_select_chart_template).model(),
            // @api.depends_context('company') @api.depends('active_selection', 'active_fallback')
            Method::new("_compute_active", super::report_methods::_compute_active)
                .depends_context(&["company"])
                .depends(&["active_selection", "active_fallback"]),
            Method::new("_compute_sql_active", super::report_methods::_compute_sql_active),
            // Python decorates the inverse with `@api.onchange('active')`
            Method::new("_inverse_active", super::report_methods::_inverse_active).onchange(&["active"]),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_if_no_variant", super::report_methods::_unlink_if_no_variant).ondelete(false),
            Method::new("_compute_display_name", super::report_methods::_compute_display_name)
                .depends(&["name", "country_id"]),
        ]
    }
}
