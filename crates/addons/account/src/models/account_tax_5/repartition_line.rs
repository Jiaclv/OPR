//! `AccountTaxRepartitionLine` (`account.tax.repartition.line`) —
//! `odoo/addons/account/models/account_tax.py` lines 5243-5313 (unit
//! account-mdl-account_tax_5): the definition of the distribution lines of a
//! tax (base/tax, invoice/refund, account, tags, factor), its compute
//! methods and the `_get_aml_target_tax_account` helper.

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------

/// `class AccountTaxRepartitionLine(models.Model)` (account_tax.py:5243):
/// `account.tax.repartition.line`.
pub struct AccountTaxRepartitionLine;

impl ModelDef for AccountTaxRepartitionLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.tax.repartition.line")              // _name
            .description("Tax Repartition Line")                     // _description
            .order("document_type, repartition_type, sequence, id")  // _order
            // _check_company_auto = True (account_tax.py:5247)
            .check_company_auto(true)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::float("factor_percent")
                .string("%")
                .default(v!(100))
                .digits((16, 12))
                .required(true)
                .help("Factor to apply on the journal items generated from this distribution line, in percents"),
            FieldDef::float("factor")
                .string("Factor Ratio")
                .compute("_compute_factor")
                .help("Factor to apply on the journal items generated from this distribution line"),
            FieldDef::selection(
                "repartition_type",
                SelectionSpec::Static(vec![("base".into(), "Base".into()), ("tax".into(), "of tax".into())]),
            )
            .string("Based On")
            .required(true)
            .default(v!("tax"))
            .help("Base on which the factor will be applied."),
            FieldDef::selection(
                "document_type",
                SelectionSpec::Static(vec![("invoice".into(), "Invoice".into()), ("refund".into(), "Refund".into())]),
            )
            .string("Related to")
            .required(true),
            FieldDef::many2one("account_id", "account.account")
                .string("Account")
                .domain("[('account_type', 'not in', ('asset_receivable', 'liability_payable', 'off_balance'))]")
                .check_company(true)
                .index(IndexSpec::BTreeNotNull)
                .help("Account on which to post the tax amount"),
            FieldDef::boolean("account_active").related("account_id.active").string("Account Active"),
            FieldDef::many2many("tag_ids", "account.account.tag", "", "", "")
                .string("Tax Grids")
                .domain(v!([v!(["applicability", "=", "taxes"])]))
                .copy(true)
                .ondelete("restrict"),
            FieldDef::many2one("tax_id", "account.tax")
                .index(IndexSpec::BTreeNotNull)
                .ondelete("cascade")
                .check_company(true),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .related("tax_id.company_id")
                .store(true)
                .help("The company this distribution line belongs to."),
            FieldDef::integer("sequence")
                .string("Sequence")
                .default(v!(1))
                .help(
                    "The order in which distribution lines are displayed and matched. For refunds to work \
                     properly, invoice distribution lines should be arranged in the same order as the credit \
                     note distribution lines they correspond to.",
                ),
            FieldDef::boolean("use_in_tax_closing")
                .string("Tax Closing Entry")
                .compute("_compute_use_in_tax_closing")
                .store(true)
                .readonly(false)
                .precompute(true),
            FieldDef::json("tag_ids_domain")
                .string("tag domain")
                .help("Dynamic domain used for the tag that can be set on tax")
                .compute("_compute_tag_ids_domain"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (account_tax.py:5248): the class attribute assignment makes
            // `check_company_domain_parent_of` the model's company domain.
            Method::new("_check_company_domain", _check_company_domain),
            // @api.depends('company_id.multi_vat_foreign_country_ids',
            //              'company_id.account_fiscal_country_id')
            Method::new("_compute_tag_ids_domain", _compute_tag_ids_domain).depends(&[
                "company_id.multi_vat_foreign_country_ids",
                "company_id.account_fiscal_country_id",
            ]),
            // @api.depends('account_id', 'repartition_type')
            Method::new("_compute_use_in_tax_closing", _compute_use_in_tax_closing)
                .depends(&["account_id", "repartition_type"]),
            // @api.depends('factor_percent')
            Method::new("_compute_factor", _compute_factor).depends(&["factor_percent"]),
            // @api.onchange('repartition_type')
            Method::new("_onchange_repartition_type", _onchange_repartition_type).onchange(&["repartition_type"]),
            Method::new("_get_aml_target_tax_account", _get_aml_target_tax_account),
        ]
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

method! {
    /// `_check_company_domain(self, companies)` (account_tax.py:5248): the
    /// class attribute assignment
    /// `_check_company_domain = models.check_company_domain_parent_of`.
    pub async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let domain = odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?;
        Ok(Ret::Value(domain))
    }
}

method! {
    /// `_compute_tag_ids_domain(self)` (account_tax.py:5280), `@api.depends(
    /// 'company_id.multi_vat_foreign_country_ids',
    /// 'company_id.account_fiscal_country_id')`: the dynamic domain of the
    /// tax grids, restricted to the fiscal country and the foreign VAT
    /// countries of the company.
    pub async fn _compute_tag_ids_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rep_line in recs.iter() {
            // allowed_country_ids = (False, rep_line.company_id.account_fiscal_country_id.id,
            //                         *rep_line.company_id.multi_vat_foreign_country_ids.ids,)
            let company = rep_line.recs("company_id").await?;
            let fiscal_country = record_id_of(&company.recs("account_fiscal_country_id").await?)?;
            let multi_vat_country_ids = company.get("multi_vat_foreign_country_ids").await?;
            let mut allowed_country_ids = vec![Value::Bool(false), fiscal_country];
            if let Some(ids) = multi_vat_country_ids.as_slice() {
                for id in ids {
                    allowed_country_ids.push(match id.as_i64() {
                        Some(id) => Value::Int(id),
                        None => Value::Bool(false),
                    });
                }
            }
            let allowed_country_ids = Value::Tuple(allowed_country_ids);
            rep_line
                .set(
                    "tag_ids_domain",
                    v!([v!(["applicability", "=", "taxes"]), v!(["country_id", "in", allowed_country_ids])]),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

/// Python `.id` of a singleton recordset value (`False` for an empty one).
fn record_id_of(recs: &Records) -> OdooResult<Value> {
    match recs.ids().first() {
        Some(id) => Ok(match id.as_i64() {
            Some(id) => Value::Int(id),
            None => Value::Bool(false),
        }),
        None => Ok(Value::Bool(false)),
    }
}

method! {
    /// `_compute_use_in_tax_closing(self)` (account_tax.py:5286),
    /// `@api.depends('account_id', 'repartition_type')`: a tax repartition
    /// line is used in tax closing when it is a tax line on a balance-sheet
    /// account (not an income nor an expense one).
    pub async fn _compute_use_in_tax_closing(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for rep_line in recs.iter() {
            // rep_line.use_in_tax_closing = (
            //     rep_line.repartition_type == 'tax'
            //     and rep_line.account_id
            //     and rep_line.account_id.internal_group not in ('income', 'expense')
            // )
            let repartition_type = rep_line.get("repartition_type").await?;
            let account_id = rep_line.get("account_id").await?;
            let use_in_tax_closing = if repartition_type == v!("tax") && account_id.is_truthy() {
                let internal_group = rep_line.recs("account_id").await?.get("internal_group").await?;
                internal_group != v!("income") && internal_group != v!("expense")
            } else {
                false
            };
            rep_line.set("use_in_tax_closing", Value::from(use_in_tax_closing)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_factor(self)` (account_tax.py:5295),
    /// `@api.depends('factor_percent')`: the ratio form of the percent
    /// factor.
    pub async fn _compute_factor(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            // record.factor = record.factor_percent / 100.0
            let factor_percent = record.get("factor_percent").await?;
            let factor_percent = factor_percent
                .to_f64()
                .ok_or_else(|| OdooError::internal("factor_percent is not a float"))?;
            record.set("factor", Value::from(factor_percent / 100.0)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_repartition_type(self)` (account_tax.py:5300),
    /// `@api.onchange('repartition_type')`: a base repartition line carries
    /// no account.
    pub async fn _onchange_repartition_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // if self.repartition_type == 'base': self.account_id = None
        if recs.get("repartition_type").await? == v!("base") {
            recs.set("account_id", Value::Null).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_aml_target_tax_account(self, force_caba_exigibility=False)`
    /// (account_tax.py:5304): get the default tax account to set on a
    /// business line.
    ///
    /// :return: An account.account record or an empty recordset.
    pub async fn _get_aml_target_tax_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force_caba_exigibility: bool = p.get("force_caba_exigibility", false)?;
        p.done()?;
        recs.ensure_one()?;
        let tax_id = recs.recs("tax_id").await?;
        // if not force_caba_exigibility and self.tax_id.tax_exigibility == 'on_payment'
        //    and not self.env.context.get('caba_no_transition_account'):
        //     return self.tax_id.cash_basis_transition_account_id
        // else:
        //     return self.account_id
        if !force_caba_exigibility
            && tax_id.get("tax_exigibility").await? == v!("on_payment")
            && !recs
                .env()
                .context()
                .get("caba_no_transition_account")
                .map(|value| value.is_truthy())
                .unwrap_or(false)
        {
            Ok(Ret::Records(tax_id.recs("cash_basis_transition_account_id").await?))
        } else {
            Ok(Ret::Records(recs.recs("account_id").await?))
        }
    }
}

// ---------------------------------------------------------------------------
// Tests (null-cursor fixtures; see the entry file)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;
    use std::sync::Arc;

    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldArgs, FloatDigits, MethodSpec};
    use odoo_orm::identifiers::Id;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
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

    /// A minimal class with the given fields (set up), for the comodels the
    /// methods touch.
    fn stub_class(name: &str, fields: Vec<FieldDef>) -> ModelClass {
        let mut class = ModelClass::new(name, ModelMeta::new(name));
        for field in fields {
            class.fields.insert(field.name.clone(), defined(name, field));
        }
        class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
        install(class, Vec::new())
    }

    /// The unit's model class, with its fields set up and its methods
    /// installed over the base ones.
    fn repartition_line_class() -> ModelClass {
        let mut class = ModelClass::new("account.tax.repartition.line", AccountTaxRepartitionLine.meta());
        class.fields.insert(
            "id".to_string(),
            defined("account.tax.repartition.line", FieldDef::id()),
        );
        for field in AccountTaxRepartitionLine.fields() {
            class.fields.insert(
                field.name.clone(),
                defined("account.tax.repartition.line", field),
            );
        }
        install(class, AccountTaxRepartitionLine.methods())
    }

    /// A registry with the repartition line model and the stubs its methods
    /// touch, on a null-cursor superuser environment.
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.tax.repartition.line", Arc::new(repartition_line_class()));
        registry.set_model(
            "account.tax",
            Arc::new(stub_class(
                "account.tax",
                vec![
                    FieldDef::selection(
                        "tax_exigibility",
                        odoo_orm::fields::SelectionSpec::Static(vec![
                            ("invoice".into(), "Based on Invoice".into()),
                            ("on_payment".into(), "Based on Payment".into()),
                        ]),
                    ),
                    FieldDef::many2one("cash_basis_transition_account_id", "account.account"),
                ],
            )),
        );
        registry.set_model(
            "account.account",
            Arc::new(stub_class(
                "account.account",
                vec![FieldDef::selection(
                    "internal_group",
                    odoo_orm::fields::SelectionSpec::Static(vec![
                        ("equity".into(), "Equity".into()),
                        ("asset".into(), "Assets".into()),
                        ("liability".into(), "Liabilities".into()),
                        ("income".into(), "Income".into()),
                        ("expense".into(), "Expenses".into()),
                        ("off_balance".into(), "Off-Balance Sheet".into()),
                    ]),
                )],
            )),
        );
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![
                    FieldDef::many2one("account_fiscal_country_id", "res.country"),
                    FieldDef::many2many("multi_vat_foreign_country_ids", "res.country", "", "", ""),
                ],
            )),
        );
        registry.set_model("res.country", Arc::new(stub_class("res.country", vec![FieldDef::char("name")])));
        Environment::new(Cursor::null("test_db"), odoo::init::SUPERUSER_ID, context, true, Arc::new(registry))
            .expect("environment")
    }

    /// A seeded repartition line.
    async fn line_of(env: &Environment, id: i64, values: Object) -> Records {
        let recs = env.model("account.tax.repartition.line").browse(vec![Id::Db(id)]);
        recs.update_cache(values, false).await.expect("seed the line");
        recs
    }

    /// Run ``method`` on ``recs`` with the written field protected, like the
    /// compute machinery does.
    async fn compute(env: &Environment, field: &str, recs: &Records, method: &str) -> OdooResult<()> {
        let class = env.registry().get_model("account.tax.repartition.line").expect("class");
        let field_def = class.get_field(field).expect("field").clone();
        env.protecting(vec![(vec![field_def], recs.clone())], || async {
            recs.call(method, &[], &Object::new()).await.map(|_| ())
        })
        .await
    }

    /// The meta attributes of the class (account_tax.py:5244-5248).
    #[test]
    fn test_meta_attributes() {
        let meta = AccountTaxRepartitionLine.meta();
        assert_eq!(meta.name.as_deref(), Some("account.tax.repartition.line"));
        assert_eq!(meta.description.as_deref(), Some("Tax Repartition Line"));
        assert_eq!(meta.order.as_deref(), Some("document_type, repartition_type, sequence, id"));
        assert_eq!(meta.check_company_auto, Some(true));
        assert!(!meta.abstract_ && !meta.transient);
    }

    /// The fields, in the order of the Python file (account_tax.py:5250-5277).
    #[test]
    fn test_field_names_in_python_order() {
        let fields = AccountTaxRepartitionLine.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "factor_percent",
                "factor",
                "repartition_type",
                "document_type",
                "account_id",
                "account_active",
                "tag_ids",
                "tax_id",
                "company_id",
                "sequence",
                "use_in_tax_closing",
                "tag_ids_domain",
            ]
        );
    }

    /// The attributes of the fields the Python declaration gives explicitly.
    #[test]
    fn test_field_attributes() {
        let fields = AccountTaxRepartitionLine.fields();
        let by_name = |name: &str| fields.iter().find(|f| f.name == name).expect("field");

        // factor_percent = fields.Float(string="%", default=100, digits=(16, 12),
        //                               required=True, help=...)
        let factor_percent = by_name("factor_percent");
        assert_eq!(factor_percent.ty, odoo_orm::fields::FieldType::Float);
        assert_eq!(factor_percent.string.as_deref(), Some("%"));
        match &factor_percent.default {
            Some(MethodSpec::Static(value)) => assert_eq!(*value, v!(100)),
            _ => panic!("factor_percent default must be the static 100"),
        }
        // digits=(16, 12) lives in the Float args
        match &factor_percent.args {
            FieldArgs::Float { digits, .. } => assert_eq!(digits, &Some(FloatDigits::Pair(16, 12))),
            _ => panic!("factor_percent must carry Float args"),
        }
        assert_eq!(factor_percent.required, Some(true));

        // factor = fields.Float(string="Factor Ratio", compute="_compute_factor", help=...)
        let factor = by_name("factor");
        assert_eq!(factor.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_factor"));
        assert_eq!(factor.string.as_deref(), Some("Factor Ratio"));

        // repartition_type = fields.Selection(..., required=True, default='tax', help=...)
        let repartition_type = by_name("repartition_type");
        assert_eq!(repartition_type.string.as_deref(), Some("Based On"));
        assert_eq!(repartition_type.required, Some(true));
        match &repartition_type.default {
            Some(MethodSpec::Static(value)) => assert_eq!(*value, v!("tax")),
            _ => panic!("repartition_type default must be 'tax'"),
        }

        // document_type = fields.Selection(..., required=True)
        let document_type = by_name("document_type");
        assert_eq!(document_type.string.as_deref(), Some("Related to"));
        assert_eq!(document_type.required, Some(true));

        // account_id = fields.Many2one(comodel_name='account.account', domain=...,
        //                              check_company=True, index='btree_not_null', help=...)
        let account_id = by_name("account_id");
        assert_eq!(account_id.comodel(), Some("account.account"));
        assert_eq!(account_id.index, Some(IndexSpec::BTreeNotNull));
        assert_eq!(many2one_check_company(&account_id.args), Some(true));

        // account_active = fields.Boolean(related='account_id.active', string="Account Active")
        let account_active = by_name("account_active");
        assert_eq!(account_active.related.as_deref(), Some("account_id.active"));

        // tag_ids = fields.Many2many(comodel_name='account.account.tag', domain=...,
        //                            copy=True, ondelete='restrict')
        let tag_ids = by_name("tag_ids");
        assert_eq!(tag_ids.comodel(), Some("account.account.tag"));
        assert_eq!(tag_ids.copy, Some(true));
        assert_eq!(
            match &tag_ids.args {
                FieldArgs::Many2many { ondelete, .. } => ondelete.clone(),
                _ => panic!("tag_ids must carry Many2many args"),
            },
            Some("restrict".to_string()),
        );

        // tax_id = fields.Many2one(comodel_name='account.tax', index='btree_not_null',
        //                          ondelete='cascade', check_company=True)
        let tax_id = by_name("tax_id");
        assert_eq!(tax_id.comodel(), Some("account.tax"));
        assert_eq!(tax_id.index, Some(IndexSpec::BTreeNotNull));
        assert_eq!(
            match &tax_id.args {
                FieldArgs::Many2one { ondelete, .. } => ondelete.clone(),
                _ => panic!("tax_id must carry Many2one args"),
            },
            Some("cascade".to_string()),
        );
        assert_eq!(many2one_check_company(&tax_id.args), Some(true));

        // company_id = fields.Many2one(related="tax_id.company_id", store=True, help=...)
        let company_id = by_name("company_id");
        assert_eq!(company_id.related.as_deref(), Some("tax_id.company_id"));
        assert_eq!(company_id.store, Some(true));

        // sequence = fields.Integer(string="Sequence", default=1, help=...)
        let sequence = by_name("sequence");
        match &sequence.default {
            Some(MethodSpec::Static(value)) => assert_eq!(*value, v!(1)),
            _ => panic!("sequence default must be the static 1"),
        }

        // use_in_tax_closing = fields.Boolean(compute='_compute_use_in_tax_closing',
        //                                     store=True, readonly=False, precompute=True)
        let use_in_tax_closing = by_name("use_in_tax_closing");
        assert_eq!(
            use_in_tax_closing.compute.as_ref().and_then(MethodSpec::as_name),
            Some("_compute_use_in_tax_closing")
        );
        assert_eq!(use_in_tax_closing.store, Some(true));
        assert_eq!(use_in_tax_closing.readonly, Some(false));
        assert_eq!(use_in_tax_closing.precompute, Some(true));

        // tag_ids_domain = fields.Json(string="tag domain", help=...,
        //                              compute="_compute_tag_ids_domain")
        let tag_ids_domain = by_name("tag_ids_domain");
        assert_eq!(tag_ids_domain.ty, odoo_orm::fields::FieldType::Json);
        assert_eq!(tag_ids_domain.string.as_deref(), Some("tag domain"));
        assert_eq!(
            tag_ids_domain.compute.as_ref().and_then(MethodSpec::as_name),
            Some("_compute_tag_ids_domain")
        );
    }

    /// The methods and their decorators, in the Python order.
    #[test]
    fn test_methods_and_decorations() {
        let methods = AccountTaxRepartitionLine.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_check_company_domain",
                "_compute_tag_ids_domain",
                "_compute_use_in_tax_closing",
                "_compute_factor",
                "_onchange_repartition_type",
                "_get_aml_target_tax_account",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).expect("method").flags.clone();
        assert_eq!(
            flags_of("_compute_tag_ids_domain").depends,
            vec![
                "company_id.multi_vat_foreign_country_ids".to_string(),
                "company_id.account_fiscal_country_id".to_string(),
            ]
        );
        assert_eq!(
            flags_of("_compute_use_in_tax_closing").depends,
            vec!["account_id".to_string(), "repartition_type".to_string()]
        );
        assert_eq!(flags_of("_compute_factor").depends, vec!["factor_percent".to_string()]);
        assert_eq!(flags_of("_onchange_repartition_type").onchange, vec!["repartition_type".to_string()]);
    }

    /// `_compute_factor` (account_tax.py:5295): factor = factor_percent/100.
    #[tokio::test]
    async fn test_compute_factor() {
        let env = test_env(Object::new());
        let recs = line_of(&env, 1, vals! {"factor_percent": v!(100.0)}).await;
        compute(&env, "factor", &recs, "_compute_factor").await.expect("compute");
        assert_eq!(recs.get("factor").await.expect("value"), v!(1.0));

        let recs = line_of(&env, 2, vals! {"factor_percent": v!(-50.0)}).await;
        compute(&env, "factor", &recs, "_compute_factor").await.expect("compute");
        assert_eq!(recs.get("factor").await.expect("value"), v!(-0.5));
    }

    /// `_compute_use_in_tax_closing` (account_tax.py:5286): a tax line on a
    /// balance-sheet account.
    #[tokio::test]
    async fn test_compute_use_in_tax_closing() {
        let env = test_env(Object::new());
        // tax line on an asset account: True
        let recs = line_of(&env, 1, vals! {"repartition_type": "tax", "account_id": v!(10)}).await;
        env.model("account.account").browse(vec![Id::Db(10)]).update_cache(vals! {"internal_group": "asset"}, false).await.expect("seed");
        compute(&env, "use_in_tax_closing", &recs, "_compute_use_in_tax_closing").await.expect("compute");
        assert_eq!(recs.get("use_in_tax_closing").await.expect("value"), v!(true));

        // tax line on an income account: False
        let recs = line_of(&env, 2, vals! {"repartition_type": "tax", "account_id": v!(11)}).await;
        env.model("account.account").browse(vec![Id::Db(11)]).update_cache(vals! {"internal_group": "income"}, false).await.expect("seed");
        compute(&env, "use_in_tax_closing", &recs, "_compute_use_in_tax_closing").await.expect("compute");
        assert_eq!(recs.get("use_in_tax_closing").await.expect("value"), v!(false));

        // tax line on an expense account: False
        let recs = line_of(&env, 3, vals! {"repartition_type": "tax", "account_id": v!(12)}).await;
        env.model("account.account").browse(vec![Id::Db(12)]).update_cache(vals! {"internal_group": "expense"}, false).await.expect("seed");
        compute(&env, "use_in_tax_closing", &recs, "_compute_use_in_tax_closing").await.expect("compute");
        assert_eq!(recs.get("use_in_tax_closing").await.expect("value"), v!(false));

        // a base line: False, even on an asset account
        let recs = line_of(&env, 4, vals! {"repartition_type": "base", "account_id": v!(10)}).await;
        compute(&env, "use_in_tax_closing", &recs, "_compute_use_in_tax_closing").await.expect("compute");
        assert_eq!(recs.get("use_in_tax_closing").await.expect("value"), v!(false));

        // a tax line without account: False
        let recs = line_of(&env, 5, vals! {"repartition_type": "tax", "account_id": v!(false)}).await;
        compute(&env, "use_in_tax_closing", &recs, "_compute_use_in_tax_closing").await.expect("compute");
        assert_eq!(recs.get("use_in_tax_closing").await.expect("value"), v!(false));
    }

    /// `_compute_tag_ids_domain` (account_tax.py:5280): the fiscal country
    /// and the foreign VAT countries of the company. The `allowed_country_ids`
    /// Python tuple is stored through the Json field, whose round-trip turns
    /// it into an array (as Python's own JSON storage does).
    #[tokio::test]
    async fn test_compute_tag_ids_domain() {
        let env = test_env(Object::new());
        env.model("res.company").browse(vec![Id::Db(1)]).update_cache(
            vals! {"account_fiscal_country_id": v!(5), "multi_vat_foreign_country_ids": v!([8, 9])},
            false,
        ).await.expect("seed");
        let recs = line_of(&env, 1, vals! {"company_id": v!(1)}).await;

        compute(&env, "tag_ids_domain", &recs, "_compute_tag_ids_domain").await.expect("compute");
        let expected = v!([
            v!(["applicability", "=", "taxes"]),
            v!(["country_id", "in", v!([false, 5, 8, 9])]),
        ]);
        assert_eq!(recs.get("tag_ids_domain").await.expect("value"), expected);

        // without a fiscal country and foreign VAT countries: (False,) — a
        // company without any of the two
        env.model("res.company").browse(vec![Id::Db(2)]).update_cache(
            vals! {"account_fiscal_country_id": v!(false), "multi_vat_foreign_country_ids": v!(false)},
            false,
        ).await.expect("seed");
        let recs = line_of(&env, 2, vals! {"company_id": v!(2)}).await;
        compute(&env, "tag_ids_domain", &recs, "_compute_tag_ids_domain").await.expect("compute");
        let expected = v!([
            v!(["applicability", "=", "taxes"]),
            v!(["country_id", "in", v!([false, false])]),
        ]);
        assert_eq!(recs.get("tag_ids_domain").await.expect("value"), expected);
    }

    /// `_onchange_repartition_type` (account_tax.py:5300): a base line drops
    /// its account. The onchange runs on a new record, like in the client.
    #[tokio::test]
    async fn test_onchange_repartition_type_clears_the_account() {
        let env = test_env(Object::new());
        let recs = env
            .model("account.tax.repartition.line")
            .new_record(vals! {"repartition_type": "base", "account_id": v!(10)}, None, None)
            .await
            .expect("new record");
        recs.call("_onchange_repartition_type", &[], &Object::new()).await.expect("onchange");
        assert!(!recs.get("account_id").await.expect("value").is_truthy());

        // a tax line keeps its account
        let recs = env
            .model("account.tax.repartition.line")
            .new_record(vals! {"repartition_type": "tax", "account_id": v!(10)}, None, None)
            .await
            .expect("new record");
        recs.call("_onchange_repartition_type", &[], &Object::new()).await.expect("onchange");
        assert!(recs.get("account_id").await.expect("value").is_truthy());
    }

    /// `_get_aml_target_tax_account` (account_tax.py:5304): the cash-basis
    /// transition account of an `on_payment` tax, the line account otherwise.
    #[tokio::test]
    async fn test_get_aml_target_tax_account() {
        // an on_payment tax with a transition account
        let env = test_env(Object::new());
        env.model("account.tax").browse(vec![Id::Db(7)]).update_cache(
            vals! {"tax_exigibility": "on_payment", "cash_basis_transition_account_id": v!(42)},
            false,
        ).await.expect("seed");
        let recs = line_of(&env, 1, vals! {"tax_id": v!(7), "account_id": v!(10)}).await;
        let ret = recs.call("_get_aml_target_tax_account", &[], &Object::new()).await.expect("target");
        let Ret::Records(account) = ret else {
            panic!("_get_aml_target_tax_account must return a recordset");
        };
        assert_eq!(account.model_name(), "account.account");
        assert_eq!(account.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(), vec![Some(42)]);

        // force_caba_exigibility=True: the line account
        let ret = recs
            .call("_get_aml_target_tax_account", &[v!(true)], &Object::new())
            .await
            .expect("target");
        let Ret::Records(account) = ret else {
            panic!("_get_aml_target_tax_account must return a recordset");
        };
        assert_eq!(account.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(), vec![Some(10)]);

        // the context key bypasses the transition account too
        let env = test_env(vals! {"caba_no_transition_account": v!(true)});
        env.model("account.tax").browse(vec![Id::Db(7)]).update_cache(
            vals! {"tax_exigibility": "on_payment", "cash_basis_transition_account_id": v!(42)},
            false,
        ).await.expect("seed");
        let recs = line_of(&env, 1, vals! {"tax_id": v!(7), "account_id": v!(10)}).await;
        let ret = recs.call("_get_aml_target_tax_account", &[], &Object::new()).await.expect("target");
        let Ret::Records(account) = ret else {
            panic!("_get_aml_target_tax_account must return a recordset");
        };
        assert_eq!(account.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(), vec![Some(10)]);

        // an on_invoice tax: the line account
        let env = test_env(Object::new());
        env.model("account.tax").browse(vec![Id::Db(7)]).update_cache(
            vals! {"tax_exigibility": "invoice", "cash_basis_transition_account_id": v!(42)},
            false,
        ).await.expect("seed");
        let recs = line_of(&env, 1, vals! {"tax_id": v!(7), "account_id": v!(10)}).await;
        let ret = recs.call("_get_aml_target_tax_account", &[], &Object::new()).await.expect("target");
        let Ret::Records(account) = ret else {
            panic!("_get_aml_target_tax_account must return a recordset");
        };
        assert_eq!(account.ids().iter().map(|id| id.as_i64()).collect::<Vec<_>>(), vec![Some(10)]);
    }

    /// `_check_company_domain` (account_tax.py:5248, the
    /// `check_company_domain_parent_of` assignment): with no company, the
    /// company-less records only.
    #[tokio::test]
    async fn test_check_company_domain_without_companies() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax.repartition.line").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_check_company_domain", &[v!([])], &Object::new())
            .await
            .expect("_check_company_domain");
        let expected = v!([v!(["company_id", "=", false])]);
        assert!(matches!(ret, Ret::Value(ref domain) if domain.py_eq(&expected)));
    }

    /// The `check_company` argument of a many2one field's args.
    fn many2one_check_company(args: &FieldArgs) -> Option<bool> {
        match args {
            FieldArgs::Many2one { check_company, .. } => *check_company,
            _ => None,
        }
    }

    /// `defs()` is provided by the entry file, listing this class second.
    #[test]
    fn test_module_is_account() {
        assert_eq!(AccountTaxRepartitionLine.module(), "account");
    }
}
