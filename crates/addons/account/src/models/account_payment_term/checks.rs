//! Port of the constraint and delete-guard methods of `AccountPaymentTerm`
//! (`odoo/addons/account/models/account_payment_term.py` lines 154-167 and
//! 256-259).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::{float_round, RoundingMethod};

use super::{f64_of, i64_of, ids_value_list};

method! {
    /// `_check_lines(self)` (account_payment_term.py:155),
    /// `@api.constrains('line_ids', 'early_discount')`.
    pub async fn _check_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let round_precision: i64 = super::into_value(
            recs
                .model("decimal.precision")
                .call("precision_get", &[v!("Payment Terms")], &Object::new())
                .await?,
        )
        .to_i64()
        .ok_or_else(|| OdooError::internal("decimal.precision.precision_get did not return an int"))?;
        for terms in recs.iter() {
            let line_ids = terms.recs("line_ids").await?;
            let mut total_percent = 0.0;
            for line in line_ids.iter() {
                if line.get("value").await? == v!("percent") {
                    total_percent += f64_of(&line.get("value_amount").await?, "value_amount")?;
                }
            }
            // `float_round(total_percent, precision_digits=round_precision)` —
            // the default `rounding_method='HALF-UP'`
            let rounded = float_round(total_percent, Some(round_precision), None, RoundingMethod::HalfUp)?;
            if rounded != 100.0 {
                return Err(OdooError::validation(
                    "The Payment Term must have at least one percent line and the sum of the percent must be 100%.",
                ));
            }
            let early_discount = terms.get("early_discount").await?.is_truthy();
            if line_ids.len() > 1 && early_discount {
                return Err(OdooError::validation(
                    "The Early Payment Discount functionality can only be used with payment terms using a single 100% line. ",
                ));
            }
            if early_discount {
                let discount_percentage = f64_of(&terms.get("discount_percentage").await?, "discount_percentage")?;
                if discount_percentage <= 0.0 {
                    return Err(OdooError::validation(
                        "The Early Payment Discount must be strictly positive.",
                    ));
                }
                let discount_days = i64_of(&terms.get("discount_days").await?, "discount_days")?;
                if discount_days <= 0 {
                    return Err(OdooError::validation(
                        "The Early Payment Discount days must be strictly positive.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_unlink_except_referenced_terms(self)` (account_payment_term.py:257),
    /// `@api.ondelete(at_uninstall=False)`: refuse to delete payment terms an
    /// invoice still references.
    pub async fn _unlink_except_referenced_terms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let referenced = recs
            .model("account.move")
            .search_count(
                &v!([v!(["invoice_payment_term_id", "in", Value::from_vec(ids_value_list(recs)?)])]),
                Some(1),
            )
            .await?;
        if referenced > 0 {
            return Err(OdooError::user(
                "Uh-oh! Those payment terms are quite popular and can't be deleted since there are still some records referencing them. How about archiving them instead?",
            ));
        }
        Ok(Ret::None)
    }
}
