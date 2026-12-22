//! Port of `AccountReportColumn` and `AccountReportExternalValue`
//! (`odoo/addons/account/models/account_report.py` lines 1039-1081): the two
//! definition-only classes of account_report.py (unit
//! account-mdl-account_report) — no method overrides, only metas and fields.

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

use super::{figure_type_selection, id_or_false};

/// `class AccountReportColumn(models.Model)` (account_report.py:1039): one
/// column of an accounting report (`_name = 'account.report.column'`).
pub struct AccountReportColumn;

impl ModelDef for AccountReportColumn {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.report.column")        // _name
            .description("Accounting Report Column")   // _description
            .order("sequence, id")                     // _order
            // _expression_label_uniq = models.Constraint(...) (account_report.py:1053)
            .sql_constraint(SqlConstraint::new(
                "_expression_label_uniq",
                "unique(report_id, expression_label)",
                "The Expression label must be unique per account report.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").translate(true).required(true),
            FieldDef::char("expression_label").string("Expression Label").required(true),
            FieldDef::integer("sequence").string("Sequence"),
            FieldDef::many2one("report_id", "account.report")
                .string("Report")
                .index(IndexSpec::BTreeNotNull)
                .required(true)
                .ondelete("cascade"),
            FieldDef::boolean("sortable").string("Sortable"),
            FieldDef::selection("figure_type", figure_type_selection())
                .string("Figure Type")
                .default(v!("monetary"))
                .required(true),
            FieldDef::boolean("blank_if_zero").string("Blank if Zero")
                .help("When checked, 0 values will not show in this column."),
            FieldDef::many2one("custom_audit_action_id", "ir.actions.act_window").string("Custom Audit Action"),
        ]
    }
}

/// `class AccountReportExternalValue(models.Model)` (account_report.py:1059):
/// an external value of a report expression
/// (`_name = 'account.report.external.value'`, `_inherit =
/// ['res.currency.rate.consolidation.mixin']`, `_check_company_auto = True`,
/// `_order = 'date, id'`).
pub struct AccountReportExternalValue;

impl ModelDef for AccountReportExternalValue {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit` with `_name` kept (the redefinition case of contract §4)
        ModelMeta {
            inherit: vec!["res.currency.rate.consolidation.mixin".into()],
            ..ModelMeta::new("account.report.external.value")
                .description("Accounting Report External Value") // _description
                .check_company_auto(true)                        // _check_company_auto
                .order("date, id")                              // _order
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true),
            FieldDef::float("value").string("Numeric Value"),
            FieldDef::char("text_value").string("Text Value"),
            FieldDef::date("date").required(true),
            FieldDef::many2one("target_report_expression_id", "account.report.expression")
                .string("Target Expression")
                .required(true)
                .ondelete("cascade"),
            FieldDef::many2one("target_report_line_id", "account.report.line")
                .string("Target Line")
                .related("target_report_expression_id.report_line_id"),
            FieldDef::char("target_report_expression_label")
                .string("Target Expression Label")
                .related("target_report_expression_id.label"),
            FieldDef::many2one("report_country_id", "res.country")
                .string("Country")
                .related("target_report_line_id.report_id.country_id"),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .default("_default_company_id"),

            // Carryover fields
            FieldDef::char("carryover_origin_expression_label").string("Origin Expression Label"),
            FieldDef::many2one("carryover_origin_report_line_id", "account.report.line").string("Origin Line"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `default=lambda self: self.env.company` (account_report.py:1076)
            Method::new("_default_company_id", _default_company_id),
        ]
    }
}

method! {
    /// The `default=lambda self: self.env.company` of `company_id`
    /// (account_report.py:1076): the port's default methods return a `Value`
    /// (the company id, contract §13), where Python returns a recordset.
    pub async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        Ok(Ret::Value(id_or_false(&company)?))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_column_meta_and_fields() {
        let def = AccountReportColumn;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.report.column"));
        assert_eq!(meta.description.as_deref(), Some("Accounting Report Column"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_expression_label_uniq");
        assert_eq!(meta.sql_constraints[0].definition, "unique(report_id, expression_label)");
        assert_eq!(
            meta.sql_constraints[0].message,
            "The Expression label must be unique per account report."
        );

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "expression_label", "sequence", "report_id", "sortable", "figure_type",
                "blank_if_zero", "custom_audit_action_id",
            ]
        );
        let figure_type = fields.iter().find(|f| f.name == "figure_type").unwrap();
        assert_eq!(figure_type.required, Some(true));
        assert!(
            matches!(&figure_type.default, Some(odoo_orm::fields::MethodSpec::Static(value)) if *value == v!("monetary")),
            "figure_type defaults to 'monetary'"
        );
    }

    #[test]
    fn test_external_value_meta_and_fields() {
        let def = AccountReportExternalValue;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.report.external.value"));
        assert_eq!(meta.description.as_deref(), Some("Accounting Report External Value"));
        assert_eq!(meta.order.as_deref(), Some("date, id"));
        assert!(meta.check_company_auto.unwrap_or(false));
        // `_inherit = ['res.currency.rate.consolidation.mixin']` with `_name`
        assert_eq!(
            meta.inherit.as_slice(),
            &["res.currency.rate.consolidation.mixin".to_string()],
        );

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "value", "text_value", "date", "target_report_expression_id",
                "target_report_line_id", "target_report_expression_label", "report_country_id",
                "company_id", "carryover_origin_expression_label", "carryover_origin_report_line_id",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        assert_eq!(field_of("date").required, Some(true));
        assert_eq!(
            field_of("target_report_line_id").related.as_deref(),
            Some("target_report_expression_id.report_line_id"),
        );
        assert_eq!(
            field_of("report_country_id").related.as_deref(),
            Some("target_report_line_id.report_id.country_id"),
        );
        assert!(field_of("company_id").default.is_some());
    }
}
