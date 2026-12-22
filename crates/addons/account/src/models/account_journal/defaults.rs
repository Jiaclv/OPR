//! Port of the default helpers of `AccountJournal`
//! (`odoo/addons/account/models/account_journal.py` lines 51-82) and the
//! `default=lambda` of `company_id` (line 164).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use super::env_ref;
use super::model::static_selection_of;

method! {
    /// `_default_inbound_payment_methods(self)` (account_journal.py:51).
    pub async fn _default_inbound_payment_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let method = env_ref(recs, "account.account_payment_method_manual_in").await?;
        Ok(Ret::Records(method))
    }
}

method! {
    /// `_default_outbound_payment_methods(self)` (account_journal.py:54).
    pub async fn _default_outbound_payment_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let method = env_ref(recs, "account.account_payment_method_manual_out").await?;
        Ok(Ret::Records(method))
    }
}

method! {
    /// `_get_bank_statements_available_sources(self)` (account_journal.py:57),
    /// the `selection` callable of `bank_statements_source`.
    pub async fn _get_bank_statements_available_sources(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([v!(["undefined", "Undefined Yet"])])))
    }
}

method! {
    /// `_default_invoice_reference_model(self)` (account_journal.py:60),
    /// `@api.model`: get the invoice reference model according to the
    /// company's country.
    pub async fn _default_invoice_reference_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let code = company.recs("country_id").await?.get("code").await?;
        // `country_code and country_code.lower()`
        let country_code = if code.is_truthy() {
            Value::from(code.to_string().to_lowercase())
        } else {
            code
        };
        if country_code.is_truthy() {
            let country_code = country_code.as_str().unwrap_or_default();
            // `self._fields['invoice_reference_model'].get_values(self.env)`
            let field = recs.class().get_field("invoice_reference_model")?;
            for (model, _label) in static_selection_of(field) {
                if model.starts_with(country_code) {
                    return Ok(Ret::Value(Value::from(model)));
                }
            }
        }
        Ok(Ret::Value(v!("odoo")))
    }
}

method! {
    /// `_get_default_account_domain(self)` (account_journal.py:70), `@api.model`:
    /// the string domain of `default_account_id`, depending on the journal type
    /// available in the evaluation context.
    pub async fn _get_default_account_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!(
            r#"[
            ('account_type', 'in', ('asset_cash', 'liability_credit_card') if type == 'bank'
                                   else ('liability_credit_card',) if type == 'credit'
                                   else ('asset_cash',) if type == 'cash'
                                   else ('income', 'income_other') if type == 'sale'
                                   else ('expense', 'expense_depreciation', 'expense_direct_cost') if type == 'purchase'
                                   else ('asset_receivable', 'asset_cash', 'asset_current', 'asset_non_current',
                                         'asset_prepayments', 'asset_fixed', 'liability_payable',
                                         'liability_credit_card', 'liability_current', 'liability_non_current',
                                         'equity', 'equity_unaffected', 'equity_retained', 'income', 'income_other', 'expense',
                                         'expense_depreciation', 'expense_direct_cost', 'off_balance'))
        ]"#
        )))
    }
}

method! {
    /// `_default_company_id(self)` (`default=lambda self: self.env.company`,
    /// account_journal.py:164).
    pub async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        let id = match company.id() {
            Ok(id) => id.to_value(),
            // an empty recordset reads as False in Python
            Err(_) => null,
        };
        Ok(Ret::Value(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::prelude::*;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::super::model::AccountJournal;

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// An `account.journal` model class carrying this unit's methods and the
    /// fields the tested paths touch, in a null-cursor environment (every
    /// statement succeeds, queries return no rows).
    fn journal_recs() -> Records {
        let mut registry = Registry::init("account_journal_defaults", Vec::new());
        let mut class = ModelClass::new("account.journal", ModelMeta::new("account.journal"));
        class.fields.insert(
            "invoice_reference_model".into(),
            defined(
                "account.journal",
                FieldDef::selection(
                    "invoice_reference_model",
                    SelectionSpec::Static(vec![
                        ("odoo".into(), "Full Reference (INV/2024/00001)".into()),
                        ("euro".into(), "European (RF83INV202400001)".into()),
                        ("number".into(), "Numbers only (202400001)".into()),
                    ]),
                ),
            ),
        );
        for method in AccountJournal.methods() {
            class.methods.insert(
                method.name.to_string(),
                StdArc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("account.journal", StdArc::new(class));
        let env = Environment::null_cursor(StdArc::new(registry));
        env.model("account.journal")
    }

    async fn call_value(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            odoo_orm::method::Ret::Value(value) => value,
            other => panic!("expected a value from {method}, got {other:?}"),
        }
    }

    #[test]
    fn test_get_default_account_domain_is_the_python_string() {
        block_on(async {
            let recs = journal_recs();
            let domain = call_value(&recs, "_get_default_account_domain", &[]).await;
            let domain = domain.as_str().expect("the domain is a string");
            assert!(domain.contains("('account_type', 'in',"));
            assert!(domain.contains("'asset_cash', 'liability_credit_card') if type == 'bank'"));
            assert!(domain.contains("'off_balance"));
        });
    }

    #[test]
    fn test_get_bank_statements_available_sources() {
        block_on(async {
            let recs = journal_recs();
            let sources = call_value(&recs, "_get_bank_statements_available_sources", &[]).await;
            let items = sources.as_slice().unwrap();
            assert_eq!(items.len(), 1);
            let pair = items[0].as_slice().unwrap();
            assert_eq!(pair[0].as_str(), Some("undefined"));
            assert_eq!(pair[1].as_str(), Some("Undefined Yet"));
        });
    }

    /// A minimal `block_on` for the async tests: the futures never await real
    /// I/O, so a poll loop with a no-op waker is enough.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, Wake, Waker};

        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: StdArc<Self>) {}
        }
        let waker = Waker::from(StdArc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        let mut fut = Box::pin(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }
}
