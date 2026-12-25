//! Port of `odoo/addons/account/models/account_tax.py` lines 1-51 (unit
//! account-mdl-account_tax): the module-level content of the file — the
//! `TYPE_TAX_USE` selection table — plus the complete `AccountTaxGroup` class
//! (`account.tax.group`, lines 23-51).
//!
//! `class AccountTax` starts at line 54 and is the *defining* part of unit
//! account-mdl-account_tax_2 (`account_tax_2.rs`), which carries the model
//! meta and every field; its methods of lines 54-1549 live there and the
//! later ones in account_tax_3 .. account_tax_5. `AccountTaxRepartitionLine`
//! (line 5243) belongs to account_tax_5. The Python imports of lines 1-14
//! belong to the parts that use them; each sibling file imports what its
//! range needs.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;

// ---------------------------------------------------------------------------
// Module constants (account_tax.py lines 16-20).
// ---------------------------------------------------------------------------

/// `TYPE_TAX_USE` (account_tax.py:16): the `type_tax_use` values of a tax,
/// in display order. The `type_tax_use` field of `account.tax`
/// (account_tax.py:64, unit account-mdl-account_tax_2) and several views of
/// other addons build their selection from it.
pub const TYPE_TAX_USE: &[(&str, &str)] = &[
    ("sale", "Sales"),
    ("purchase", "Purchases"),
    ("none", "None"),
];

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `TYPE_TAX_USE` as a field's `selection=` parameter (the `type_tax_use`
/// field of `account.tax`, account_tax.py:64).
pub fn type_tax_use_selection() -> SelectionSpec {
    SelectionSpec::Static(
        TYPE_TAX_USE
            .iter()
            .map(|(value, label)| (value.to_string(), label.to_string()))
            .collect(),
    )
}

// ---------------------------------------------------------------------------
// `AccountTaxGroup` (account_tax.py:23).
// ---------------------------------------------------------------------------

/// `class AccountTaxGroup(models.Model)` (account_tax.py:23): `account.tax.group`,
/// the grouping of taxes shown as one subtotal on the documents.
pub struct AccountTaxGroup;

impl ModelDef for AccountTaxGroup {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.tax.group")          // _name
            .description("Tax Group")                 // _description
            .order("sequence asc, id")                // _order
            // _check_company_auto = True (account_tax.py:27)
            .check_company_auto(true)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            FieldDef::integer("sequence").default(v!(10)),
            // `default=lambda self: self.env.company` (account_tax.py:32)
            FieldDef::many2one("company_id", "res.company").required(true).default("_default_company_id"),
            FieldDef::many2one("country_id", "res.country")
                .string("Country")
                .compute("_compute_country_id")
                .store(true)
                .readonly(false)
                .precompute(true)
                .help("The country for which this tax group is applicable."),
            FieldDef::char("country_code").related("country_id.code"),
            FieldDef::char("preceding_subtotal")
                .string("Preceding Subtotal")
                .help(
                    "If set, this value will be used on documents as the label of a subtotal \
                     excluding this tax group before displaying it. If not set, the tax group \
                     will be displayed after the 'Untaxed amount' subtotal.",
                )
                .translate(true),
            FieldDef::char("pos_receipt_label").string("PoS receipt label"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // the `default=lambda self: self.env.company` of `company_id`
            // (account_tax.py:32)
            Method::new("_default_company_id", _default_company_id).model(),
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (account_tax.py:28): the class attribute assignment makes
            // `check_company_domain_parent_of` the model's company domain.
            Method::new("_check_company_domain", _check_company_domain),
            Method::new("_compute_country_id", _compute_country_id).depends(&["company_id"]),
        ]
    }
}

method! {
    /// `_default_company_id(self)` — the `default=lambda self: self.env.company`
    /// of `company_id` (account_tax.py:32), `@api.model`.
    pub async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let id = match company.id() {
            Ok(id) => id.to_value(),
            // an empty recordset reads as False in Python
            Err(_) => Value::Bool(false),
        };
        Ok(Ret::Value(id))
    }
}

method! {
    /// `_check_company_domain(self, companies)` (account_tax.py:28): the class
    /// attribute assignment `_check_company_domain =
    /// models.check_company_domain_parent_of`.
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
    /// `_compute_country_id(self)` (account_tax.py:49), `@api.depends('company_id')`:
    /// the country of the group is the fiscal country of its company, or the
    /// plain company country when the company has no fiscal country.
    pub async fn _compute_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for group in recs.iter() {
            let company = group.recs("company_id").await?;
            // `group.company_id.account_fiscal_country_id or group.company_id.country_id`
            let fiscal_country = company.get("account_fiscal_country_id").await?;
            let country = if fiscal_country.is_truthy() {
                fiscal_country
            } else {
                company.get("country_id").await?
            };
            group.set("country_id", country).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `AccountTax` (account_tax.py:54): the *defining* class statement of
// `account.tax`. The plan range of this unit stops at line 51, so the fields
// and the methods of the class live in the extending units
// account-mdl-account_tax_2 (fields + lines 54-1549) .. account_tax_5; this
// unit registers what the class statement itself declares (the meta, plus the
// `_check_company_domain` class-attribute assignment).
// ---------------------------------------------------------------------------

/// `class AccountTax(models.Model)` (account_tax.py:54): `account.tax`, the
/// definition of the model (`_name`), extended by the later units of the file.
pub struct AccountTax;

impl ModelDef for AccountTax {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["mail.thread".into()],
            ..ModelMeta::new("account.tax")           // _name (account_tax.py:55)
                .description("Tax")                    // _description (account_tax.py:57)
                .order("sequence,id")                  // _order (account_tax.py:58)
                // _check_company_auto = True (account_tax.py:59)
                .check_company_auto(true)
                // _rec_names_search = ('name', 'description', 'invoice_label')
                // (account_tax.py:60)
                .rec_names_search(&["name", "description", "invoice_label"])
        }
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (account_tax.py:61): the class attribute assignment makes
            // `check_company_domain_parent_of` the model's company domain.
            Method::new("_check_company_domain", _check_company_domain),
        ]
    }
}

/// The model classes of this file, in the order of the Python file: the range
/// this unit ports defines `account.tax.group` and the class statement of
/// `account.tax` (its fields and methods are the extending units').
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountTax), Arc::new(AccountTaxGroup)]
}

// ---------------------------------------------------------------------------
// Tests: the constant tables, the model description and the control flow of
// the compute/default, on a null cursor (`Cursor::null`: every statement
// succeeds and queries return no rows — these tests exercise control flow,
// not SQL; anything needing a real database is not covered).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::collections::HashMap;

    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldDef, MethodSpec};
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{MethodChain, ModelClass};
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
    fn tax_group_class() -> ModelClass {
        let mut class = ModelClass::new("account.tax.group", AccountTaxGroup.meta());
        class.fields.insert("id".to_string(), defined("account.tax.group", FieldDef::id()));
        for field in AccountTaxGroup.fields() {
            class.fields.insert(field.name.clone(), defined("account.tax.group", field));
        }
        install(class, AccountTaxGroup.methods())
    }

    /// A registry with the tax group model and the stubs its methods touch
    /// (`res.company` with its two country fields, `res.country`), on a
    /// null-cursor superuser environment.
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("account.tax.group", Arc::new(tax_group_class()));
        registry.set_model(
            "res.company",
            Arc::new(stub_class(
                "res.company",
                vec![
                    FieldDef::many2one("country_id", "res.country"),
                    FieldDef::many2one("account_fiscal_country_id", "res.country"),
                ],
            )),
        );
        registry.set_model(
            "res.country",
            Arc::new(stub_class("res.country", vec![FieldDef::char("code"), FieldDef::char("name")])),
        );
        Environment::new(
            Cursor::null("test_db"),
            odoo::init::SUPERUSER_ID,
            context,
            true,
            Arc::new(registry),
        )
        .expect("environment")
    }

    /// `TYPE_TAX_USE` is the Python list, in order (account_tax.py:16-20).
    #[test]
    fn test_type_tax_use_matches_the_python_list() {
        assert_eq!(
            TYPE_TAX_USE,
            &[("sale", "Sales"), ("purchase", "Purchases"), ("none", "None")],
        );
        assert_eq!(TYPE_TAX_USE.len(), 3);
    }

    /// `TYPE_TAX_USE` as a field's `selection=` (the `type_tax_use` field of
    /// `account.tax`, account_tax.py:64).
    #[test]
    fn test_type_tax_use_selection_spec() {
        let spec = type_tax_use_selection();
        let SelectionSpec::Static(pairs) = spec else {
            panic!("type_tax_use_selection() must be a static selection");
        };
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[0], ("sale".to_string(), "Sales".to_string()));
        assert_eq!(pairs[2], ("none".to_string(), "None".to_string()));
    }

    /// The meta attributes of the class (account_tax.py:24-27).
    #[test]
    fn test_meta_attributes() {
        let meta = AccountTaxGroup.meta();
        assert_eq!(meta.name.as_deref(), Some("account.tax.group"));
        assert_eq!(meta.description.as_deref(), Some("Tax Group"));
        assert_eq!(meta.order.as_deref(), Some("sequence asc, id"));
        assert_eq!(meta.check_company_auto, Some(true));
        assert!(!meta.abstract_ && !meta.transient);
    }

    /// The fields, in the order of the Python file (account_tax.py:30-46).
    #[test]
    fn test_field_names_in_python_order() {
        let fields = AccountTaxGroup.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            ["name", "sequence", "company_id", "country_id", "country_code", "preceding_subtotal", "pos_receipt_label"],
        );
    }

    /// The attributes of the fields the Python declaration gives explicitly.
    #[test]
    fn test_field_attributes() {
        let fields = AccountTaxGroup.fields();
        let by_name = |name: &str| fields.iter().find(|f| f.name == name).expect("field");

        // name = fields.Char(required=True, translate=True)
        let name = by_name("name");
        assert_eq!(name.ty, odoo_orm::fields::FieldType::Char);
        assert_eq!(name.required, Some(true));
        assert!(name.is_translated());

        // sequence = fields.Integer(default=10)
        let sequence = by_name("sequence");
        assert_eq!(sequence.ty, odoo_orm::fields::FieldType::Integer);
        assert_eq!(sequence.default.as_ref().and_then(MethodSpec::as_name), None);
        match &sequence.default {
            Some(MethodSpec::Static(value)) => assert_eq!(*value, v!(10)),
            _ => panic!("sequence default must be the static 10"),
        }

        // company_id = fields.Many2one('res.company', required=True,
        //                              default=lambda self: self.env.company)
        let company_id = by_name("company_id");
        assert_eq!(company_id.comodel(), Some("res.company"));
        assert_eq!(company_id.required, Some(true));
        assert_eq!(company_id.default.as_ref().and_then(MethodSpec::as_name), Some("_default_company_id"));

        // country_id = fields.Many2one(comodel_name='res.country',
        //                              compute='_compute_country_id', store=True,
        //                              readonly=False, precompute=True, help=...)
        let country_id = by_name("country_id");
        assert_eq!(country_id.comodel(), Some("res.country"));
        assert_eq!(country_id.string.as_deref(), Some("Country"));
        assert_eq!(country_id.compute.as_ref().and_then(MethodSpec::as_name), Some("_compute_country_id"));
        assert_eq!(country_id.store, Some(true));
        assert_eq!(country_id.readonly, Some(false));
        assert_eq!(country_id.precompute, Some(true));
        assert_eq!(country_id.help.as_deref(), Some("The country for which this tax group is applicable."));

        // country_code = fields.Char(related="country_id.code")
        let country_code = by_name("country_code");
        assert_eq!(country_code.related.as_deref(), Some("country_id.code"));

        // preceding_subtotal = fields.Char(string="Preceding Subtotal",
        //                                  help=..., translate=True)
        let preceding = by_name("preceding_subtotal");
        assert_eq!(preceding.string.as_deref(), Some("Preceding Subtotal"));
        assert!(preceding.is_translated());
        let help = preceding.help.as_deref().expect("help");
        assert!(help.starts_with("If set, this value will be used on documents as the label of a subtotal"));
        assert!(help.ends_with("after the 'Untaxed amount' subtotal."));

        // pos_receipt_label = fields.Char(string='PoS receipt label')
        assert_eq!(by_name("pos_receipt_label").string.as_deref(), Some("PoS receipt label"));
    }

    /// `_compute_country_id` (account_tax.py:49): the fiscal country of the
    /// company wins.
    #[tokio::test]
    async fn test_compute_country_id_prefers_the_fiscal_country() {
        let env = test_env(Object::new());
        let class = env.registry().get_model("account.tax.group").expect("group class");
        let recs = env.model("account.tax.group").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"company_id": v!(1)}, false).await.expect("seed the cache");
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company
            .update_cache(
                vals! {"account_fiscal_country_id": v!(2), "country_id": v!(3)},
                false,
            )
            .await
            .expect("seed the cache");

        let country_id = class.get_field("country_id").expect("field").clone();
        env.protecting(
            vec![(vec![country_id], recs.clone())],
            || async { recs.call("_compute_country_id", &[], &Object::new()).await.map(|_| ()) },
        )
        .await
        .expect("compute");
        assert_eq!(recs.get("country_id").await.expect("value"), v!(2));
    }

    /// `_compute_country_id`: without a fiscal country, the plain country of
    /// the company.
    #[tokio::test]
    async fn test_compute_country_id_falls_back_on_the_company_country() {
        let env = test_env(Object::new());
        let class = env.registry().get_model("account.tax.group").expect("group class");
        let recs = env.model("account.tax.group").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"company_id": v!(1)}, false).await.expect("seed the cache");
        let company = env.model("res.company").browse(vec![Id::Db(1)]);
        company
            .update_cache(
                vals! {"account_fiscal_country_id": v!(false), "country_id": v!(3)},
                false,
            )
            .await
            .expect("seed the cache");

        let country_id = class.get_field("country_id").expect("field").clone();
        env.protecting(
            vec![(vec![country_id], recs.clone())],
            || async { recs.call("_compute_country_id", &[], &Object::new()).await.map(|_| ()) },
        )
        .await
        .expect("compute");
        assert_eq!(recs.get("country_id").await.expect("value"), v!(3));
    }

    /// `_compute_country_id`: a group without a company (shared between all
    /// companies) has no country. The port reads an empty many2one as the
    /// null value, Python as False; both are falsy.
    #[tokio::test]
    async fn test_compute_country_id_without_company_is_false() {
        let env = test_env(Object::new());
        let class = env.registry().get_model("account.tax.group").expect("group class");
        let recs = env.model("account.tax.group").browse(vec![Id::Db(1)]);
        recs.update_cache(vals! {"company_id": v!(false)}, false).await.expect("seed the cache");

        let country_id = class.get_field("country_id").expect("field").clone();
        env.protecting(
            vec![(vec![country_id], recs.clone())],
            || async { recs.call("_compute_country_id", &[], &Object::new()).await.map(|_| ()) },
        )
        .await
        .expect("compute");
        assert!(!recs.get("country_id").await.expect("value").is_truthy());
    }

    /// `_default_company_id` (account_tax.py:32): the current company of the
    /// environment.
    #[tokio::test]
    async fn test_default_company_id_follows_the_env_company() {
        let env = test_env(vals! {"allowed_company_ids": v!([7])});
        let recs = env.model("account.tax.group");
        let ret = recs
            .call("_default_company_id", &[], &Object::new())
            .await
            .expect("_default_company_id");
        assert!(matches!(ret, Ret::Value(ref value) if *value == v!(7)));
    }

    /// `_check_company_domain` (account_tax.py:28, the
    /// `check_company_domain_parent_of` assignment): with no company, the
    /// company-less records only.
    #[tokio::test]
    async fn test_check_company_domain_without_companies() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax.group").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_check_company_domain", &[v!([])], &Object::new())
            .await
            .expect("_check_company_domain");
        let expected = v!([v!(["company_id", "=", false])]);
        assert!(matches!(ret, Ret::Value(ref domain) if domain.py_eq(&expected)));
    }

    /// `_check_company_domain` with a company ids string: the parent_of form.
    #[tokio::test]
    async fn test_check_company_domain_string_form() {
        let env = test_env(Object::new());
        let recs = env.model("account.tax.group").browse(vec![Id::Db(1)]);
        let ret = recs
            .call("_check_company_domain", &[v!("1,2")], &Object::new())
            .await
            .expect("_check_company_domain");
        let expected = v!([
            v!("|"),
            v!(["company_id", "=", false]),
            v!(["company_id", "parent_of", "1,2"]),
        ]);
        assert!(matches!(ret, Ret::Value(ref domain) if domain.py_eq(&expected)));
    }

    /// `defs()` lists the classes of the range in the Python file order: the
    /// defining `AccountTax` class statement (account_tax.py:54, added at the
    /// integration) followed by `AccountTaxGroup` (:23).
    #[test]
    fn test_defs_lists_the_tax_group() {
        let defs = defs();
        assert_eq!(defs.len(), 2);
        assert_eq!(defs[0].meta().name.as_deref(), Some("account.tax"));
        assert_eq!(defs[1].meta().name.as_deref(), Some("account.tax.group"));
        assert_eq!(defs[0].module(), "account");
        assert_eq!(defs[1].module(), "account");
    }
}
