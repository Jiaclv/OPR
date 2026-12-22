//! Port of `odoo/addons/account/models/account_move.py` lines 3082-3135 (unit
//! account-mdl-account_move_4): the product catalog methods and the early
//! payment discount helpers of `AccountMove`.

use odoo::prelude::*;

use odoo_orm::domains::Domain;
use odoo_orm::fields_numeric::float_get_digits;
use odoo_orm::method::{Params, Ret};

use super::{ids_of_value, ret_value};

/// The domain list of a `Domain`, as the `Value` the dynamic calls carry.
pub(crate) fn domain_value(domain: &Domain) -> Value {
    Value::from_vec(domain.iter_legacy())
}

odoo_orm::method! {
    /// `_get_action_add_from_catalog_extra_context()` (account_move.py:3082):
    /// the extra context of the "add from catalog" action, for the
    /// purchase documents.
    pub(crate) async fn _get_action_add_from_catalog_extra_context(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let res = ret_value(cx.call_super(recs, args, kwargs).await?, "super()._get_action_add_from_catalog_extra_context()")?;
        let mut res = res
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("super()._get_action_add_from_catalog_extra_context() did not return a dict"))?;
        // Python: `if self.is_purchase_document()`
        let is_purchase = ret_value(recs.call("is_purchase_document", &[], &Object::new()).await?, "is_purchase_document")?;
        if is_purchase.is_truthy() {
            res.insert("is_purchase_document".to_string(), Value::Bool(true));
            let partner = recs.recs("partner_id").await?;
            if !partner.is_empty() {
                res.insert("search_default_seller_ids".to_string(), partner.get("name").await?);
            }
        }
        // Python: `self.line_ids._fields['price_unit'].get_digits(self.env)`
        let line_recs = recs.env().model("account.move.line");
        let price_unit = line_recs.class().get_field("price_unit")?;
        let digits = float_get_digits(price_unit, recs.env()).await?;
        res.insert(
            "product_catalog_digits".to_string(),
            match digits {
                Some((total, scale)) => Value::Tuple(vec![Value::Int(total), Value::Int(scale)]),
                None => Value::Bool(false),
            },
        );
        Ok(Ret::Value(Value::Object(res)))
    }
}

odoo_orm::method! {
    /// `_get_catalog_currency()` (account_move.py:3092): the currency of the
    /// catalog of a move is its own `currency_id`.
    pub(crate) async fn _get_catalog_currency(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let currency = recs.recs("currency_id").await?;
        if currency.is_empty() {
            cx.call_super(recs, args, kwargs).await
        } else {
            Ok(Ret::Records(currency))
        }
    }
}

odoo_orm::method! {
    /// `_get_product_catalog_domain()` (account_move.py:3095): only the
    /// products that can be sold can be added from the catalog of a sale
    /// document, the purchasable ones for a purchase document.
    pub(crate) async fn _get_product_catalog_domain(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let domain = ret_value(cx.call_super(recs, args, kwargs).await?, "super()._get_product_catalog_domain()")?;
        let mut domain = Domain::new(&domain)?;
        // Python: `if self.is_sale_document()` / `if self.is_purchase_document()`
        let is_sale = ret_value(recs.call("is_sale_document", &[], &Object::new()).await?, "is_sale_document")?;
        if is_sale.is_truthy() {
            domain = domain.and_(Domain::condition("sale_ok", "=", Value::Bool(true)));
            return Ok(Ret::Value(domain_value(&domain)));
        }
        let is_purchase = ret_value(recs.call("is_purchase_document", &[], &Object::new()).await?, "is_purchase_document")?;
        if is_purchase.is_truthy() {
            domain = domain.and_(Domain::condition("purchase_ok", "=", Value::Bool(true)));
            return Ok(Ret::Value(domain_value(&domain)));
        }
        // In case of an entry
        Ok(Ret::Value(domain_value(&domain)))
    }
}

odoo_orm::method! {
    /// `_is_readonly()` (account_move.py:3104): a canceled move is readonly.
    pub(crate) async fn _is_readonly(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let readonly = ret_value(cx.call_super(recs, args, kwargs).await?, "super()._is_readonly()")?;
        if readonly.is_truthy() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        let state = recs.get("state").await?;
        Ok(Ret::Value(Value::from(state.py_eq(&v!("cancel")))))
    }
}

odoo_orm::method! {
    /// `_get_product_price_type()` (account_move.py:3107): the standard price
    /// is the catalog price type of a purchase document, the list price
    /// otherwise.
    pub(crate) async fn _get_product_price_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let is_purchase = ret_value(recs.call("is_purchase_document", &[], &Object::new()).await?, "is_purchase_document")?;
        if is_purchase.is_truthy() {
            Ok(Ret::Value(v!("standard_price")))
        } else {
            Ok(Ret::Value(v!("list_price")))
        }
    }
}

odoo_orm::method! {
    /// `_has_sections()` (account_move.py:3111): sections are available on
    /// `account.move`.
    pub(crate) async fn _has_sections(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Bool(true)))
    }
}

odoo_orm::method! {
    /// `_is_eligible_for_early_payment_discount(currency, reference_date)`
    /// (account_move.py:3117): whether the move is currently eligible for an
    /// early payment discount, and therefore needs an `epd` line.
    ///
    /// Deviation: the `currency` argument of the Python call is a
    /// `res.currency` recordset; a recordset cannot travel through a dynamic
    /// call (contract §13), so the port carries its ids (`False` for an empty
    /// one) and browses them back here.
    pub(crate) async fn _is_eligible_for_early_payment_discount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let currency_value: Value = p.get("currency", Value::Bool(false))?;
        let reference_date: Value = p.get("reference_date", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;

        let payment_terms = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    Ok(display_type.py_eq(&v!("payment_term")))
                })
            })
            .await?;

        // Python: `self.currency_id == currency and ...`
        let currency = recs.model("res.currency").browse(ids_of_value(&currency_value));
        if currency != recs.recs("currency_id").await? {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        // Python: `self.move_type in self._early_payment_discount_move_types()`
        let move_types = ret_value(
            recs.call("_early_payment_discount_move_types", &[], &Object::new()).await?,
            "_early_payment_discount_move_types",
        )?;
        let move_type = recs.get("move_type").await?;
        let in_move_types = move_types
            .as_slice()
            .map(|types| types.iter().any(|ty| ty.py_eq(&move_type)))
            .unwrap_or(false);
        if !in_move_types {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        // Python: `self.invoice_payment_term_id.early_discount`
        let early_discount = recs.recs("invoice_payment_term_id").await?.get("early_discount").await?;
        if !early_discount.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }

        // Python: `(not reference_date
        //           or not self.invoice_date
        //           or ((existing_discount_date := payment_terms[0].discount_date)
        //               and reference_date <= existing_discount_date))`
        if !reference_date.is_truthy() || !recs.get("invoice_date").await?.is_truthy() {
            // eligible on that count
        } else {
            // Python: `payment_terms[0]` — an empty recordset raises IndexError
            let Some(first_id) = payment_terms.ids().first().cloned() else {
                return Err(OdooError::internal("list index out of range"));
            };
            let existing_discount_date = payment_terms.browse([first_id]).get("discount_date").await?;
            if !existing_discount_date.is_truthy() {
                return Ok(Ret::Value(Value::Bool(false)));
            }
            let reference_date = reference_date
                .as_date()
                .ok_or_else(|| OdooError::internal("reference_date must be a date"))?;
            let existing_discount_date = existing_discount_date
                .as_date()
                .ok_or_else(|| OdooError::internal("discount_date must be a date"))?;
            if reference_date > existing_discount_date {
                return Ok(Ret::Value(Value::Bool(false)));
            }
        }

        // Python: `not (payment_terms.sudo().matched_debit_ids
        //               + payment_terms.sudo().matched_credit_ids)`
        let payment_terms_sudo = payment_terms.sudo(true);
        let matched_debit = payment_terms_sudo.recs("matched_debit_ids").await?;
        let matched_credit = payment_terms_sudo.recs("matched_credit_ids").await?;
        let matched = matched_debit.concat_one(&matched_credit)?;
        Ok(Ret::Value(Value::from(matched.is_empty())))
    }
}

odoo_orm::method! {
    /// `_early_payment_discount_move_types()` (account_move.py:3134): the
    /// move types that can carry an early payment discount.
    pub(crate) async fn _early_payment_discount_move_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Tuple(vec![
            v!("out_invoice"),
            v!("out_receipt"),
            v!("in_invoice"),
            v!("in_receipt"),
        ])))
    }
}
