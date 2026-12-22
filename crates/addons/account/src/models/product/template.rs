//! Port of `class ProductTemplate` (`odoo/addons/account/models/product.py`
//! lines 76-332, unit account-mdl-product): the `ModelDef` description of the
//! `product.template` extension — taxes, income/expense accounts, valuation
//! and cost method — plus the registration of its methods. The method bodies
//! live in the sibling [`super::template_methods`] module.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DomainSpec, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

use super::template_methods;

/// `default=lambda self: self.env.companies.account_sale_tax_id or
/// self.env.companies.root_id.sudo().account_sale_tax_id`
/// (product.py:83; the purchase twin at product.py:90): the default taxes of
/// the current companies, or of the root company.
fn company_tax_default(company_field: &'static str) -> MethodSpec {
    MethodSpec::Default(Arc::new(move |recs: &Records| {
        Box::pin(async move {
            let companies = recs.env().companies().await?;
            let taxes = companies.mapped_recs(company_field).await?;
            if !taxes.is_empty() {
                return Ok(Value::from_vec(super::ids_list_value_of(&taxes)));
            }
            let root = companies.mapped_recs("root_id").await?.sudo(true);
            let taxes = root.recs(company_field).await?;
            Ok(Value::from_vec(super::ids_list_value_of(&taxes)))
        }) as odoo_orm::fields::BoxedFieldFuture<'_, Value>
    }))
}

/// The static selection of `valuation` / `property_valuation`
/// (product.py:110-113).
pub(crate) fn valuation_selection() -> SelectionSpec {
    SelectionSpec::Static(
        [
            ("periodic", "Periodic (at closing)"),
            ("real_time", "Perpetual (at invoicing)"),
        ]
        .iter()
        .map(|(v, l)| (v.to_string(), l.to_string()))
        .collect(),
    )
}

/// The static selection of `cost_method` / `property_cost_method`
/// (product.py:118-121).
pub(crate) fn cost_method_selection() -> SelectionSpec {
    SelectionSpec::Static(
        [
            ("standard", "Standard Price"),
            ("average", "Average Cost (AVCO)"),
        ]
        .iter()
        .map(|(v, l)| (v.to_string(), l.to_string()))
        .collect(),
    )
}

/// `class ProductTemplate(models.Model)` (product.py:76): the accounting
/// extension of `product.template`.
pub struct ProductTemplate;

impl ModelDef for ProductTemplate {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        // a pure extension: no `_name`, only the `_inherit`
        ModelMeta::extending(&["product.template"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2many("taxes_id", "account.tax", "product_taxes_rel", "prod_id", "tax_id")
                .string("Sales Taxes")
                .help("Default taxes used when selling the product")
                .domain(DomainSpec::Static(v!([v!(["type_tax_use", "=", "sale"])])))
                .default(company_tax_default("account_sale_tax_id")),
            FieldDef::char("tax_string").compute("_compute_tax_string"),
            FieldDef::many2many(
                "supplier_taxes_id",
                "account.tax",
                "product_supplier_taxes_rel",
                "prod_id",
                "tax_id",
            )
            .string("Purchase Taxes")
            .help("Default taxes used when buying the product")
            .domain(DomainSpec::Static(v!([v!(["type_tax_use", "=", "purchase"])])))
            .default(company_tax_default("account_purchase_tax_id")),
            FieldDef::many2one("property_account_income_id", "account.account")
                .string("Income Account")
                .help("Keep this field empty to use the default value from the product category.")
                .company_dependent()
                .ondelete("restrict")
                .domain(DomainSpec::from(super::ACCOUNT_DOMAIN)),
            FieldDef::boolean("property_account_income_active")
                .string("Income Account Active")
                .related("property_account_income_id.active"),
            FieldDef::many2one("property_account_expense_id", "account.account")
                .string("Expense Account")
                .help("Keep this field empty to use the default value from the product category. If anglo-saxon accounting with automated valuation method is configured, the expense account on the product category will be used.")
                .company_dependent()
                .ondelete("restrict")
                .domain(DomainSpec::from(super::ACCOUNT_DOMAIN)),
            FieldDef::boolean("property_account_expense_active")
                .string("Expense Account Active")
                .related("property_account_expense_id.active"),
            FieldDef::many2many("account_tag_ids", "account.account.tag", "", "", "")
                .string("Account Tags")
                .help("Tags to be set on the base and tax journal items created for this product.")
                .domain(DomainSpec::from("[('applicability', '=', 'products')]")),
            FieldDef::char("fiscal_country_codes").compute("_compute_fiscal_country_codes"),
            FieldDef::selection("valuation", valuation_selection())
                .string("Valuation")
                .compute("_compute_valuation")
                .search("_search_valuation"),
            FieldDef::selection("cost_method", cost_method_selection())
                .string("Cost Method")
                .compute("_compute_cost_method"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_product_accounts", template_methods::_get_product_accounts),
            Method::new("_get_category_account", template_methods::_get_category_account),
            Method::new("get_product_accounts", template_methods::get_product_accounts),
            // @api.depends('company_id') @api.depends_context('allowed_company_ids')
            Method::new("_compute_fiscal_country_codes", template_methods::_compute_fiscal_country_codes)
                .depends(&["company_id"])
                .depends_context(&["allowed_company_ids"]),
            Method::new("_search_valuation", template_methods::_search_valuation),
            // @api.depends_context('company') @api.depends('is_storable', 'categ_id.property_valuation')
            Method::new("_compute_valuation", template_methods::_compute_valuation)
                .depends(&["is_storable", "categ_id.property_valuation"])
                .depends_context(&["company"]),
            // @api.depends_context('company') @api.depends('categ_id.property_cost_method')
            Method::new("_compute_cost_method", template_methods::_compute_cost_method)
                .depends(&["categ_id.property_cost_method"])
                .depends_context(&["company"]),
            // @api.depends('taxes_id', 'list_price') @api.depends_context('company')
            Method::new("_compute_tax_string", template_methods::_compute_tax_string)
                .depends(&["taxes_id", "list_price"])
                .depends_context(&["company"]),
            Method::new("_construct_tax_string", template_methods::_construct_tax_string),
            // @api.constrains('uom_id')
            Method::new("_check_uom_not_in_invoice", template_methods::_check_uom_not_in_invoice)
                .constrains(&["uom_id"]),
            // @api.onchange('type')
            Method::new("_onchange_type", template_methods::_onchange_type).onchange(&["type"]),
            Method::new("_force_default_sale_tax", template_methods::_force_default_sale_tax),
            Method::new("_force_default_purchase_tax", template_methods::_force_default_purchase_tax),
            Method::new("_force_default_tax", template_methods::_force_default_tax),
            // @api.model_create_multi
            Method::new("create", template_methods::create).create_multi(),
            Method::new("write", template_methods::write),
            Method::new("_get_list_price", template_methods::_get_list_price),
            Method::new("_get_price_diff_account", template_methods::_get_price_diff_account),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ProductTemplate.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "taxes_id",
                "tax_string",
                "supplier_taxes_id",
                "property_account_income_id",
                "property_account_income_active",
                "property_account_expense_id",
                "property_account_expense_active",
                "account_tag_ids",
                "fiscal_country_codes",
                "valuation",
                "cost_method",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // taxes_id: explicit m2m table/columns and the sale domain
        let taxes = field_of("taxes_id");
        assert_eq!(taxes.comodel(), Some("account.tax"));
        assert!(matches!(
            &taxes.args,
            odoo_orm::fields::FieldArgs::Many2many { relation, domain: DomainSpec::Static(v), .. }
                if relation.as_deref() == Some("product_taxes_rel")
                    && *v == v!([v!(["type_tax_use", "=", "sale"])])
        ));
        assert!(matches!(taxes.default, Some(MethodSpec::Default(_))));
        // valuation: computed, searchable, not stored
        let compute_name = |field: &FieldDef| field.compute.as_ref().and_then(MethodSpec::as_name);
        let search_name = |field: &FieldDef| field.search.as_ref().and_then(MethodSpec::as_name);
        let valuation = field_of("valuation");
        assert_eq!(compute_name(valuation), Some("_compute_valuation"));
        assert_eq!(search_name(valuation), Some("_search_valuation"));
        assert_eq!(valuation.store, None);
        // tax_string / fiscal_country_codes are plain computed chars
        assert_eq!(compute_name(field_of("tax_string")), Some("_compute_tax_string"));
        assert_eq!(
            compute_name(field_of("fiscal_country_codes")),
            Some("_compute_fiscal_country_codes")
        );
        // the income/expense accounts are company dependent with ACCOUNT_DOMAIN
        for name in ["property_account_income_id", "property_account_expense_id"] {
            let field = field_of(name);
            assert!(field.company_dependent, "{name} is company_dependent");
            assert!(matches!(
                &field.args,
                odoo_orm::fields::FieldArgs::Many2one { ondelete, domain: DomainSpec::Expr(expr), .. }
                    if ondelete.as_deref() == Some("restrict") && expr == super::super::ACCOUNT_DOMAIN
            ));
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ProductTemplate.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_product_accounts",
                "_get_category_account",
                "get_product_accounts",
                "_compute_fiscal_country_codes",
                "_search_valuation",
                "_compute_valuation",
                "_compute_cost_method",
                "_compute_tax_string",
                "_construct_tax_string",
                "_check_uom_not_in_invoice",
                "_onchange_type",
                "_force_default_sale_tax",
                "_force_default_purchase_tax",
                "_force_default_tax",
                "create",
                "write",
                "_get_list_price",
                "_get_price_diff_account",
            ]
        );
        // the decorators of the Python source
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        assert!(flags_of("create").create_multi);
        assert_eq!(flags_of("_check_uom_not_in_invoice").constrains, vec!["uom_id"]);
        assert_eq!(flags_of("_onchange_type").onchange, vec!["type"]);
        let depends_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.depends.clone();
        assert_eq!(
            depends_of("_compute_fiscal_country_codes"),
            vec!["company_id".to_string()]
        );
        assert_eq!(flags_of("_compute_fiscal_country_codes").depends_context, vec!["allowed_company_ids"]);
        assert_eq!(
            depends_of("_compute_valuation"),
            vec!["is_storable".to_string(), "categ_id.property_valuation".to_string()]
        );
        assert_eq!(flags_of("_compute_valuation").depends_context, vec!["company"]);
    }
}
