//! The global discount and down payment preparation of
//! `odoo/addons/account/models/account_tax.py` lines 3863-3966 (unit
//! account-mdl-account_tax_4): `_prepare_global_discount_lines`,
//! `_prepare_base_lines_for_down_payment` and `_prepare_down_payment_lines`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

use super::dispatch;
use super::helpers::fix_base_lines_tax_details_on_manual_tax_amounts;
use super::reduce::{prepare_discountable_base_lines, reduce_base_lines_to_target_amount};
use super::util;

// ---------------------------------------------------------------------------
// GLOBAL DISCOUNT — `_prepare_global_discount_lines` (account_tax.py:3863-3901)
// ---------------------------------------------------------------------------

method! {
    /// `_prepare_global_discount_lines(base_lines, company, amount_type, amount, computation_key='global_discount', grouping_function=None)`:
    /// prepare negative lines to be added representing a global discount.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company of the base lines.
    /// :param amount_type:         'fixed' or 'percent' indicating the type of the discount.
    /// :param amount:              The amount to be discounted in case of 'fixed' amount_type. Otherwise, a percentage [0-100].
    /// :param computation_key:     The key that will be used to split the base lines to round the tax amounts.
    /// :param grouping_function:   An optional function taking a base line as parameter and returning a grouping key
    ///                             being the way the base lines will be aggregated all together.
    ///                             By default, the base lines will be aggregated by taxes.
    /// :return:                    The negative base lines representing the global discount.
    ///     (account_tax.py:3863)
    pub(crate) async fn _prepare_global_discount_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        let amount_type: String = util::required(&mut p, "amount_type")?;
        let amount: f64 = util::required(&mut p, "amount")?;
        let computation_key: Value = p.get("computation_key", Value::from("global_discount"))?;
        let grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        p.done()?;
        // `grouping_function` is a Python callable (pos_urban_piper passes one):
        // it cannot travel through the dynamic-call convention, only `None` is
        // accepted here.
        if grouping_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3883 the callable grouping_function cannot travel through \
                 the dynamic-call convention (needs a callable convention with the caller units)"
            );
        }
        Ok(Value::from_vec(
            prepare_global_discount_lines(
                recs,
                &util::value_list(&base_lines)?,
                &company,
                &amount_type,
                amount,
                &computation_key,
                None,
            )
            .await?,
        )
        .into())
    }
}

/// The body of `_prepare_global_discount_lines`: returns the negative base
/// lines representing the global discount.
pub(crate) async fn prepare_global_discount_lines(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
    amount_type: &str,
    amount: f64,
    computation_key: &Value,
    grouping_function: Option<util::UserGrouping<'_>>,
) -> OdooResult<Vec<Value>> {
    // discountable_base_lines = self._prepare_discountable_base_lines(base_lines, company)
    let discountable_base_lines = prepare_discountable_base_lines(recs, base_lines, company, None).await?;
    // new_base_lines = self._reduce_base_lines_to_target_amount(
    //     base_lines=discountable_base_lines, company=company, amount_type=amount_type,
    //     amount=-amount, computation_key=computation_key, grouping_function=grouping_function)
    let mut new_base_lines = reduce_base_lines_to_target_amount(
        recs,
        &discountable_base_lines,
        company,
        amount_type,
        -amount,
        computation_key,
        grouping_function,
        None,
    )
    .await?;
    // self._fix_base_lines_tax_details_on_manual_tax_amounts(base_lines=new_base_lines, company=company)
    fix_base_lines_tax_details_on_manual_tax_amounts(&mut new_base_lines, None).await?;
    Ok(new_base_lines)
}

// ---------------------------------------------------------------------------
// DOWN PAYMENT — `_prepare_base_lines_for_down_payment` (account_tax.py:3907-3926)
// ---------------------------------------------------------------------------

method! {
    /// `_prepare_base_lines_for_down_payment(base_lines, company, exclude_function=None)`:
    /// prepare base lines on which we can compute down payments.
    /// This method wrap all part of base lines / taxes that are not eligible for a down payment into the base amount.
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company of the base lines.
    /// :param exclude_function:    An optional function taking a base line and a tax_data as parameter and returning
    ///                             a boolean indicating if the tax_data has to be exclude from the computation.
    /// :return:                    The negative base lines representing the global discount.
    ///     (account_tax.py:3907)
    pub(crate) async fn _prepare_base_lines_for_down_payment(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        let exclude_function: Value = p.get("exclude_function", Value::Bool(false))?;
        p.done()?;
        // `exclude_function` is a Python callable: it cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        let exclude_function = if exclude_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3919 the callable exclude_function cannot travel through \
                 the dynamic-call convention (needs a callable convention with the caller units)"
            );
        } else {
            None
        };
        Ok(Value::from_vec(
            prepare_base_lines_for_down_payment(recs, &util::value_list(&base_lines)?, &company, exclude_function)
                .await?,
        )
        .into())
    }
}

/// The body of `_prepare_base_lines_for_down_payment`:
/// `dispatch_exclude_function = lambda base_line, tax_data:
///  not tax_data['tax']._can_be_discounted() or (exclude_function and exclude_function(base_line, tax_data))`
/// then `_dispatch_taxes_into_new_base_lines(base_lines, company, dispatch_exclude_function)`.
pub(crate) async fn prepare_base_lines_for_down_payment(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
    exclude_function: Option<util::UserPredicate2<'_>>,
) -> OdooResult<Vec<Value>> {
    dispatch::dispatch_taxes_into_new_base_lines_impl(
        recs,
        base_lines,
        company,
        &util::Exclude::NotDiscountable(exclude_function),
    )
    .await
}

// ---------------------------------------------------------------------------
// DOWN PAYMENT — `_prepare_down_payment_lines` (account_tax.py:3928-3966)
// ---------------------------------------------------------------------------

method! {
    /// `_prepare_down_payment_lines(base_lines, company, amount_type, amount, computation_key='down_payment', grouping_function=None)`:
    /// prepare the base lines to be added representing a down payment.
    ///
    /// [!] Mirror of the same method in account_tax.js.
    /// PLZ KEEP BOTH METHODS CONSISTENT WITH EACH OTHERS.
    ///
    /// :param base_lines:          A list of base lines generated using the '_prepare_base_line_for_taxes_computation' method.
    /// :param company:             The company of the base lines.
    /// :param amount_type:         'fixed' or 'percent' indicating the type of the down payment.
    /// :param amount:              The amount of the down payment in case of 'fixed' amount_type. Otherwise, a percentage [0-100].
    /// :param computation_key:     The key that will be used to split the base lines to round the tax amounts.
    /// :param grouping_function:   An optional function taking a base line as parameter and returning a grouping key
    ///                             being the way the base lines will be aggregated all together.
    ///                             By default, the base lines will be aggregated by taxes.
    /// :return:                    The negative base lines representing the global discount.
    ///     (account_tax.py:3928)
    pub(crate) async fn _prepare_down_payment_lines(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let base_lines: Value = util::required(&mut p, "base_lines")?;
        let company: Value = util::required(&mut p, "company")?;
        let amount_type: String = util::required(&mut p, "amount_type")?;
        let amount: f64 = util::required(&mut p, "amount")?;
        let computation_key: Value = p.get("computation_key", Value::from("down_payment"))?;
        let grouping_function: Value = p.get("grouping_function", Value::Bool(false))?;
        p.done()?;
        // `grouping_function` is a Python callable: it cannot travel through
        // the dynamic-call convention, only `None` is accepted here.
        if grouping_function.is_truthy() {
            todo!(
                "TODO(port): account_tax.py:3948 the callable grouping_function cannot travel through \
                 the dynamic-call convention (needs a callable convention with the caller units)"
            );
        }
        Ok(Value::from_vec(
            prepare_down_payment_lines(
                recs,
                &util::value_list(&base_lines)?,
                &company,
                &amount_type,
                amount,
                &computation_key,
                None,
            )
            .await?,
        )
        .into())
    }
}

/// The body of `_prepare_down_payment_lines`: returns the base lines to be
/// added representing a down payment.
pub(crate) async fn prepare_down_payment_lines(
    recs: &Records,
    base_lines: &[Value],
    company: &Value,
    amount_type: &str,
    amount: f64,
    computation_key: &Value,
    grouping_function: Option<util::UserGrouping<'_>>,
) -> OdooResult<Vec<Value>> {
    // base_lines_for_dp = self._prepare_base_lines_for_down_payment(base_lines, company)
    let base_lines_for_dp = prepare_base_lines_for_down_payment(recs, base_lines, company, None).await?;
    // new_base_lines = self._reduce_base_lines_to_target_amount(
    //     base_lines=base_lines_for_dp, company=company, amount_type=amount_type,
    //     amount=amount, computation_key=computation_key, grouping_function=grouping_function)
    let mut new_base_lines = reduce_base_lines_to_target_amount(
        recs,
        &base_lines_for_dp,
        company,
        amount_type,
        amount,
        computation_key,
        grouping_function,
        None,
    )
    .await?;
    // self._fix_base_lines_tax_details_on_manual_tax_amounts(base_lines=new_base_lines, company=company)
    fix_base_lines_tax_details_on_manual_tax_amounts(&mut new_base_lines, None).await?;
    Ok(new_base_lines)
}
