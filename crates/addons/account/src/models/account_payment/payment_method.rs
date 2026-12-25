//! Port of `odoo/addons/account/models/account_payment_method.py`
//! (whole file, unit account-mdl-account_payment): `AccountPaymentMethod`
//! (`account.payment.method`) and `AccountPaymentMethodLine`
//! (`account.payment.method.line`).

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{DomainSpec, FieldDef, IndexSpec};
use odoo_orm::method::Method;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

use super::{ids_list_value_of, ids_of_value, m2o_id_value, ret_records, ret_value, selection};

// ---------------------------------------------------------------------------
// `AccountPaymentMethod` (account_payment_method.py:7).
// ---------------------------------------------------------------------------

/// `class AccountPaymentMethod(models.Model)` (account_payment_method.py:7):
/// `_name = 'account.payment.method'`, `_description = "Payment Method"`.
pub struct AccountPaymentMethod;

impl ModelDef for AccountPaymentMethod {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.payment.method")
            .description("Payment Method") // _description
            // `_name_code_unique = models.Constraint(...)` (L15)
            .sql_constraint(SqlConstraint::new(
                "_name_code_unique",
                "unique (code, payment_type)",
                "The combination code/payment type already exists!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            // For internal identification
            FieldDef::char("code").required(true),
            FieldDef::selection("payment_type", selection(&[("inbound", "Inbound"), ("outbound", "Outbound")]))
                .required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", create).create_multi(),
            Method::new("_auto_link_payment_methods", _auto_link_payment_methods),
            Method::new("_get_payment_method_domain", _get_payment_method_domain).model(),
            Method::new("_get_payment_method_information", _get_payment_method_information).model(),
            Method::new("_get_sdd_payment_method_code", _get_sdd_payment_method_code).model(),
            Method::new("unlink", unlink),
        ]
    }
}

// ---------------------------------------------------------------------------
// `AccountPaymentMethodLine` (account_payment_method.py:95).
// ---------------------------------------------------------------------------

/// `class AccountPaymentMethodLine(models.Model)` (account_payment_method.py:95):
/// `_name = 'account.payment.method.line'`, `_description = "Payment Method
/// Line"`, `_order = 'sequence, id'`, and
/// `_check_company_domain = models.check_company_domain_parent_of`.
pub struct AccountPaymentMethodLine;

impl ModelDef for AccountPaymentMethodLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.payment.method.line")
            .description("Payment Method Line") // _description
            .order("sequence, id") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // == Business fields ==
            FieldDef::char("name").compute("_compute_name").readonly(false).store(true),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::many2one("payment_method_id", "account.payment.method")
                .string("Payment Method")
                .domain(DomainSpec::from(
                    "[('payment_type', '=?', payment_type), ('id', 'in', available_payment_method_ids)]",
                ))
                .required(true)
                .index(true),
            FieldDef::many2one("payment_account_id", "account.account")
                .check_company(true)
                .copy(false)
                .ondelete("restrict")
                .domain(DomainSpec::from(
                    "['|', ('account_type', 'in', ('asset_current', 'liability_current')), ('id', '=', default_account_id)]",
                )),
            FieldDef::many2one("journal_id", "account.journal")
                .check_company(true)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::many2one("default_account_id", "account.account")
                .related("journal_id.default_account_id"),
            // == Display purpose fields ==
            FieldDef::char("code").related("payment_method_id.code"),
            // Python: `fields.Selection(related='payment_method_id.payment_type')`
            // — the selection values are the target field's, written out here.
            FieldDef::selection("payment_type", selection(&[("inbound", "Inbound"), ("outbound", "Outbound")]))
                .related("payment_method_id.payment_type"),
            FieldDef::many2one("company_id", "res.company").related("journal_id.company_id"),
            FieldDef::many2many("available_payment_method_ids", "account.payment.method", "", "", "")
                .related("journal_id.available_payment_method_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (account_payment_method.py:99): the class attribute assignment
            // makes `check_company_domain_parent_of` the company domain.
            Method::new("_check_company_domain", _check_company_domain),
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["journal_id"])
                .depends_context(&["hide_payment_journal_id"]),
            Method::new("_compute_name", _compute_name).depends(&["payment_method_id.name"]),
            Method::new("_ensure_unique_name_for_journal", _ensure_unique_name_for_journal)
                .constrains(&["name"]),
            Method::new("unlink", method_line_unlink),
        ]
    }
}

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// The classes of this submodule, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountPaymentMethod), Arc::new(AccountPaymentMethodLine)]
}

// ---------------------------------------------------------------------------
// AccountPaymentMethod methods (account_payment_method.py:20-92).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(self, vals_list)` (account_payment_method.py:21) —
    /// `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let methods_info = ret_value(
            recs.call("_get_payment_method_information", &[], &Object::new()).await?,
            "_get_payment_method_information",
        )?;
        let payment_methods = ret_records(cx.call_super(recs, args, kwargs).await?, "create")?;
        // Python: `return self._auto_link_payment_methods(payment_methods, methods_info)`
        auto_link_payment_methods_impl(recs, &payment_methods, &methods_info).await?;
        Ok(Ret::Records(payment_methods))
    }
}

odoo_orm::method! {
    /// `_auto_link_payment_methods(self, payment_methods, methods_info)`
    /// (account_payment_method.py:26): this method was extracted from create so
    /// it can be overriden in the upgrade script. In said script we can then
    /// allow for a custom behavior for the payment.method.line on the journals.
    ///
    /// The recordsets travel through the dynamic call as ids (the RPC
    /// convention, contract §14).
    pub async fn _auto_link_payment_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_methods_value: Value = p.get("payment_methods", Value::Null)?;
        let methods_info: Value = p.get("methods_info", Value::Null)?;
        p.done()?;
        let payment_methods = recs.model("account.payment.method").browse(ids_of_value(&payment_methods_value));
        auto_link_payment_methods_impl(recs, &payment_methods, &methods_info).await?;
        Ok(Ret::Records(payment_methods))
    }
}

/// The body of `_auto_link_payment_methods()`, shared by `create` (which holds
/// the recordsets directly) and the registered method (which receives ids).
async fn auto_link_payment_methods_impl(
    recs: &Records,
    payment_methods: &Records,
    methods_info: &Value,
) -> OdooResult<()> {
    for method in payment_methods.iter() {
        let code = method.get("code").await?;
        let information = methods_info
            .get(code.as_str().unwrap_or_default())
            .cloned()
            .unwrap_or_else(|| v!({}));
        let mode = information.get("mode").cloned().unwrap_or(Value::Bool(false));
        if mode == v!("multi") {
            let method_domain = ret_value(
                method.call("_get_payment_method_domain", &[code.clone()], &Object::new()).await?,
                "_get_payment_method_domain",
            )?;
            let journals = recs.model("account.journal").search(&method_domain, 0, None, None).await?;
            let mut vals_list: Vec<Object> = Vec::new();
            for journal in journals.iter() {
                vals_list.push(vals! {
                    "name": method.get("name").await?,
                    "payment_method_id": method.id()?.to_value(),
                    "journal_id": m2o_id_value(&journal),
                });
            }
            recs.model("account.payment.method.line").create(vals_list).await?;
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_get_payment_method_domain(self, code, with_currency=True, with_country=True)`
    /// (account_payment_method.py:42) — `@api.model`.
    ///
    /// :param code: string of the payment method line code to check.
    /// :param with_currency: if False (default True), ignore the currency_id
    ///     domain if it exists.
    /// :return: The domain specifying which journal can accommodate this
    ///     payment method.
    ///
    /// Python returns an `odoo.fields.Domain` object; the dynamic-call form
    /// carries the legacy (polish notation) domain list.
    pub async fn _get_payment_method_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: Value = p.get("code", Value::Null)?;
        let with_currency: bool = p.get("with_currency", true)?;
        let with_country: bool = p.get("with_country", true)?;
        p.done()?;
        let domain = get_payment_method_domain_impl(recs, &code, with_currency, with_country).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// The typed form of `_get_payment_method_domain()`: the `Domain` object.
/// Python checks `if not code:` — the truthiness of the argument itself.
pub(crate) async fn get_payment_method_domain_impl(
    recs: &Records,
    code: &Value,
    with_currency: bool,
    with_country: bool,
) -> OdooResult<Domain> {
    if !code.is_truthy() {
        // Python: `return Domain.TRUE`
        return Ok(Domain::true_());
    }
    let code = code.as_str().unwrap_or_default();
    let information = ret_value(
        recs.call("_get_payment_method_information", &[], &Object::new()).await?,
        "_get_payment_method_information",
    )?;
    let information = information.get(code).cloned().unwrap_or_else(|| v!({}));
    // Python: `information.get('type', ('bank', 'cash', 'credit'))`
    let journal_types = information
        .get("type")
        .cloned()
        .filter(Value::is_truthy)
        .unwrap_or_else(|| v!(["bank", "cash", "credit"]));
    let mut domain = Domain::condition("type", "in", journal_types);

    if with_currency {
        let currency_ids = information.get("currency_ids").cloned().filter(Value::is_truthy);
        if let Some(currency_ids) = currency_ids {
            // `Domain('currency_id', '=', False) & Domain('company_id.currency_id', 'in', currency_ids)`
            let company_currency = Domain::condition("currency_id", "=", Value::Bool(false))
                .and_(Domain::condition("company_id.currency_id", "in", currency_ids.clone()));
            domain = domain.and_(company_currency.or_(Domain::condition("currency_id", "in", currency_ids)));
        }
    }

    if with_country {
        let country_id = information.get("country_id").cloned().filter(Value::is_truthy);
        if let Some(country_id) = country_id {
            domain = domain.and_(Domain::condition("company_id.account_fiscal_country_id", "=", country_id));
        }
    }

    Ok(domain)
}

odoo_orm::method! {
    /// `_get_payment_method_information(self)` (account_payment_method.py:65)
    /// — `@api.model`: contains details about how to initialize a payment
    /// method with the code x. The contained info are:
    ///
    /// - ``mode``: One of the following:
    ///   "unique" if the method cannot be used twice on the same company,
    ///   "electronic" if the method cannot be used twice on the same company
    ///   for the same 'payment_provider_id',
    ///   "multi" if the method can be duplicated on the same journal.
    /// - ``type``: Tuple containing one or both of these items: "bank" and
    ///   "cash"
    /// - ``currency_ids``: The ids of the currency necessary on the journal
    ///   (or company) for it to be eligible.
    /// - ``country_id``: The id of the country needed on the company for it to
    ///   be eligible.
    pub async fn _get_payment_method_information(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!({
            "manual": v!({"mode": "multi", "type": v!(["bank", "cash", "credit"])}),
        })))
    }
}

odoo_orm::method! {
    /// `_get_sdd_payment_method_code(self)` (account_payment_method.py:83)
    /// — `@api.model`: TO OVERRIDE. This hook will be used to return the list
    /// of sdd payment method codes.
    pub async fn _get_sdd_payment_method_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

odoo_orm::method! {
    /// `unlink(self)` (account_payment_method.py:90).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let domain = v!([v!(["payment_method_id", "in", Value::from_vec(ids_list_value_of(recs))])]);
        recs.model("account.payment.method.line")
            .search(&domain, 0, None, None)
            .await?
            .unlink()
            .await?;
        cx.call_super(recs, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// AccountPaymentMethodLine methods (account_payment_method.py:99-166).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_company_domain(self, companies)` (account_payment_method.py:99):
    /// the class attribute assignment `_check_company_domain =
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

odoo_orm::method! {
    /// `_compute_display_name(self)` (account_payment_method.py:135).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.env().context().get("hide_payment_journal_id").is_some_and(Value::is_truthy) {
            // Python: `return super()._compute_display_name()` (inside the
            // loop, so for the whole set)
            return cx.call_super(recs, args, kwargs).await;
        }
        for method in recs.iter() {
            // sudo: account.journal - the journal name is part of the payment
            // method name, which is readable by every internal user.
            let name = method.get("name").await?.to_string();
            let journal_name = method.sudo(true).recs("journal_id").await?.get("name").await?.to_string();
            method.set("display_name", Value::from(format!("{name} ({journal_name})"))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_name(self)` (account_payment_method.py:144).
    pub async fn _compute_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for method in recs.iter() {
            if !method.get("name").await?.is_truthy() {
                let payment_method_name = method.recs("payment_method_id").await?.get("name").await?;
                method.set("name", payment_method_name).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_ensure_unique_name_for_journal(self)` (account_payment_method.py:150).
    pub async fn _ensure_unique_name_for_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.recs("journal_id")
            .await?
            .call("_check_payment_method_line_ids_multiplicity", &[], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (account_payment_method.py:153): payment method lines
    /// which are used in a payment should not be deleted from the database,
    /// only the link betweend them and the journals must be broken.
    pub async fn method_line_unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut unused_payment_method_lines = recs.clone();
        for line in recs.iter() {
            let domain = v!([v!(["payment_method_line_id", "=", line.id()?.to_value()])]);
            let payment_count = recs.model("account.payment").sudo(true).search_count(&domain, None).await?;
            if payment_count > 0 {
                unused_payment_method_lines = unused_payment_method_lines.difference(&line)?;
            }
        }

        recs.difference(&unused_payment_method_lines)?
            .write(vals! {"journal_id": Value::Bool(false)})
            .await?;

        // Python: `super(AccountPaymentMethodLine, unused_payment_method_lines).unlink()`
        cx.call_super(&unused_payment_method_lines, args, kwargs).await
    }
}

// ---------------------------------------------------------------------------
// Tests (the domain construction, no database involved).
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// An `account.payment.method` model class carrying this unit's methods,
    /// in a detached environment (no database involved).
    fn method_recs() -> Records {
        let mut registry = Registry::init("account_payment_method_test", Vec::new());
        let mut class = ModelClass::new(
            "account.payment.method",
            ModelMeta::new("account.payment.method"),
        );
        for method in AccountPaymentMethod.methods() {
            class.methods
                .insert(method.name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
        }
        registry.set_model("account.payment.method", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        env.model("account.payment.method")
    }

    async fn domain_of(recs: &Records, args: &[Value]) -> Vec<Value> {
        match recs.call("_get_payment_method_domain", args, &Object::new()).await.unwrap() {
            odoo_orm::method::Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            other => panic!("expected a domain value, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_get_payment_method_information() {
        let recs = method_recs();
        let info = match recs.call("_get_payment_method_information", &[], &Object::new()).await.unwrap() {
            odoo_orm::method::Ret::Value(value) => value,
            other => panic!("expected a value, got {other:?}"),
        };
        let manual = info.get("manual").unwrap();
        assert_eq!(manual.get("mode").unwrap(), &v!("multi"));
        // Python: `{'mode': 'multi', 'type': ('bank', 'cash', 'credit')}`
        let types = manual.get("type").unwrap().as_slice().unwrap();
        assert_eq!(types[0].as_str(), Some("bank"));
        assert_eq!(types[1].as_str(), Some("cash"));
        assert_eq!(types[2].as_str(), Some("credit"));
        assert_eq!(info.as_object().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn test_get_payment_method_domain_empty_code_is_true() {
        let recs = method_recs();
        // Python: `if not code: return Domain.TRUE`
        let legacy = domain_of(&recs, &[v!("")]).await;
        assert_eq!(legacy, vec![Value::from_vec(vec![v!(1), v!("="), v!(1)])]);
        let legacy = domain_of(&recs, &[Value::Bool(false)]).await;
        assert_eq!(legacy, vec![Value::from_vec(vec![v!(1), v!("="), v!(1)])]);
    }

    #[tokio::test]
    async fn test_get_payment_method_domain_manual() {
        let recs = method_recs();
        // Python: `Domain('type', 'in', ('bank', 'cash', 'credit'))`
        let legacy = domain_of(&recs, &[v!("manual")]).await;
        assert_eq!(legacy.len(), 1);
        let leaf = legacy[0].as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("type"));
        assert_eq!(leaf[1].as_str(), Some("in"));
        let values = leaf[2].as_slice().unwrap();
        assert_eq!(values.len(), 3);
        assert_eq!(values[0].as_str(), Some("bank"));

        // the currency and country branches are skipped (no such info for
        // 'manual'), with_currency/with_country explicitly False too
        let legacy = domain_of(&recs, &[v!("manual"), v!(false), v!(false)]).await;
        assert_eq!(legacy.len(), 1);
    }

    #[tokio::test]
    async fn test_get_sdd_payment_method_code() {
        let recs = method_recs();
        let ret = recs.call("_get_sdd_payment_method_code", &[], &Object::new()).await.unwrap();
        assert_eq!(ret_value(ret, "_get_sdd_payment_method_code").unwrap(), v!([]));
    }

    #[test]
    fn test_metas_describe_the_python_classes() {
        let method_meta = AccountPaymentMethod.meta();
        assert_eq!(method_meta.name.as_deref(), Some("account.payment.method"));
        assert_eq!(method_meta.description.as_deref(), Some("Payment Method"));
        assert_eq!(method_meta.sql_constraints.len(), 1);
        assert_eq!(method_meta.sql_constraints[0].name, "_name_code_unique");
        assert_eq!(method_meta.sql_constraints[0].definition, "unique (code, payment_type)");

        let line_meta = AccountPaymentMethodLine.meta();
        assert_eq!(line_meta.name.as_deref(), Some("account.payment.method.line"));
        assert_eq!(line_meta.description.as_deref(), Some("Payment Method Line"));
        assert_eq!(line_meta.order.as_deref(), Some("sequence, id"));

        let line_fields = AccountPaymentMethodLine.fields();
        let names: Vec<&str> = line_fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "sequence", "payment_method_id", "payment_account_id", "journal_id",
                "default_account_id", "code", "payment_type", "company_id",
                "available_payment_method_ids",
            ]
        );
        let sequence = line_fields.iter().find(|f| f.name == "sequence").unwrap();
        assert!(matches!(sequence.default, Some(odoo_orm::fields::MethodSpec::Static(ref v)) if *v == v!(10)));
    }

    #[test]
    fn test_defs_lists_the_two_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                Some("account.payment.method".to_string()),
                Some("account.payment.method.line".to_string()),
            ]
        );
    }
}
