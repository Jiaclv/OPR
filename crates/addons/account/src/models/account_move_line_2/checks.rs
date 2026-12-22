//! The constraint methods of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 1860-2004): the
//! account/journal consistency, the off-balance sheet guard, the
//! payable/receivable types, the tax-report impact, the lock dates, the
//! reconciliation guard, the cash-basis tag sharing, the matching-number
//! format and the deductible percentage.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use regex::Regex;

use super::helpers::{float_compare, is_purchase_document, py_isdecimal, ret_value};

/// `re.match(r'^((P?\d+)|(I.+))$', line.matching_number)` — the shape of a
/// matching number (`P12`, `I…` or the full-reconcile id).
static MATCHING_NUMBER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^((P?\d+)|(I.+))$").expect("valid matching-number regex"));

method! {
    /// `_check_constrains_account_id_journal_id(self)` (account_move_line.py:1860):
    /// Avoid using api.constrains for fields journal_id and account_id as in
    /// case of a write on account move and account move line in the same
    /// operation, the check would be done before all write are complete,
    /// causing a false positive.
    pub async fn _check_constrains_account_id_journal_id(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        let skip_deprecation_check =
            recs.env().context().get("skip_account_deprecation_check").is_some_and(Value::is_truthy);
        for line in recs
            .filtered(|x| {
                Box::pin(async move {
                    let display_type = x.get("display_type").await?;
                    Ok(display_type != v!("line_section")
                        && display_type != v!("line_subsection")
                        && display_type != v!("line_note"))
                })
            })
            .await?
            .iter()
        {
            let account = line.recs("account_id").await?;
            let journal = line.recs("move_id").await?.recs("journal_id").await?;

            // if not (account.active or line.is_imported or self.env.context.get(
            //         'skip_account_deprecation_check')):
            let active = !account.is_empty() && account.get("active").await?.is_truthy();
            let is_imported = line.get("is_imported").await?.is_truthy();
            if !active && !is_imported && !skip_deprecation_check {
                let name = account.get("name").await?.to_string();
                let code = account.get("code").await?.to_string();
                // _('The account %(name)s (%(code)s) is archived.', name=..., code=...)
                return Err(OdooError::user(format!("The account {name} ({code}) is archived.")));
            }

            // if account_currency and account_currency != line.company_currency_id
            //        and account_currency != line.currency_id:
            let account_currency = account.recs("currency_id").await?;
            if !account_currency.is_empty()
                && account_currency != line.recs("company_currency_id").await?
                && account_currency != line.recs("currency_id").await?
            {
                return Err(OdooError::user(
                    "The account selected on your journal entry forces to provide a secondary currency. \
                     You should remove the secondary currency on the account.",
                ));
            }

            // if account in (journal.default_account_id, journal.suspense_account_id):
            //     continue
            if account == journal.recs("default_account_id").await?
                || account == journal.recs("suspense_account_id").await?
            {
                continue;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_off_balance(self)` (account_move_line.py:1879),
    /// `@api.constrains('account_id', 'tax_ids', 'tax_line_id', 'reconciled')`.
    pub async fn _check_off_balance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.mapped_recs("move_id").await?.recs("line_ids").await?.iter() {
            let account = line.recs("account_id").await?;
            if account.get("account_type").await? == v!("off_balance") {
                // if any(a.account_type != line.account_id.account_type
                //        for a in line.move_id.line_ids.account_id):
                let account_type = account.get("account_type").await?;
                let move_accounts = line
                    .recs("move_id")
                    .await?
                    .recs("line_ids")
                    .await?
                    .mapped_recs("account_id")
                    .await?;
                for a in move_accounts.iter() {
                    if a.get("account_type").await? != account_type {
                        return Err(OdooError::user(
                            "If you want to use \"Off-Balance Sheet\" accounts, all the accounts of the \
                             journal entry must be of this type",
                        ));
                    }
                }
                if !line.recs("tax_ids").await?.is_empty() || !line.recs("tax_line_id").await?.is_empty() {
                    return Err(OdooError::user(
                        "You cannot use taxes on lines with an Off-Balance account",
                    ));
                }
                if line.get("reconciled").await?.is_truthy() {
                    return Err(OdooError::user(
                        "Lines from \"Off-Balance Sheet\" accounts cannot be reconciled",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_payable_receivable(self)` (account_move_line.py:1890),
    /// `@api.constrains('account_id', 'display_type')`.
    pub async fn _check_payable_receivable(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let account = line.recs("account_id").await?;
            let account_type = account.get("account_type").await?.to_string();
            let display_name = account.get("display_name").await?.to_string();
            let move_recs = line.recs("move_id").await?;
            if super::helpers::is_sale_document(&move_recs, true).await? {
                if account_type == "liability_payable" {
                    // self.env._("Account '%s' is of payable type, but is used in a sale operation.", ...)
                    return Err(OdooError::user(format!(
                        "Account '{display_name}' is of payable type, but is used in a sale operation."
                    )));
                }
                if line.get("display_type").await? == v!("payment_term") && account_type != "asset_receivable" {
                    return Err(OdooError::user(format!(
                        "Account '{display_name}' used for receivable line is not of receivable type. \
                         Check if the account type is correct."
                    )));
                }
                if line.get("display_type").await? != v!("payment_term") && account_type == "asset_receivable" {
                    return Err(OdooError::user(format!(
                        "Any journal item on '{display_name}' (Receivable) must have a due date."
                    )));
                }
            }
            if is_purchase_document(&move_recs, true).await? {
                if account_type == "asset_receivable" {
                    return Err(OdooError::user(format!(
                        "Account '{display_name}' is of receivable type, but is used in a purchase operation."
                    )));
                }
                if line.get("display_type").await? == v!("payment_term") && account_type != "liability_payable" {
                    return Err(OdooError::user(format!(
                        "Account '{display_name}' used for payable line is not of payable type. \
                         Check if the account type is correct."
                    )));
                }
                if line.get("display_type").await? != v!("payment_term") && account_type == "liability_payable" {
                    return Err(OdooError::user(format!(
                        "Any journal item on '{display_name}' (Payable) must have a due date."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_affect_tax_report(self)` (account_move_line.py:1908): whether the line
    /// carries something that goes to the tax report.
    pub async fn _affect_tax_report(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // return self.tax_ids or self.tax_line_id or self.tax_tag_ids.filtered(
        //     lambda x: x.applicability == "taxes")
        let tax_ids = recs.recs("tax_ids").await?;
        let result = if !tax_ids.is_empty() {
            tax_ids
        } else {
            let tax_line_id = recs.recs("tax_line_id").await?;
            if !tax_line_id.is_empty() {
                tax_line_id
            } else {
                recs
                    .recs("tax_tag_ids")
                    .await?
                    .filtered(|x| {
                        Box::pin(async move { Ok(x.get("applicability").await? == v!("taxes")) })
                    })
                    .await?
            }
        };
        Ok(Ret::Records(result))
    }
}

method! {
    /// `_check_tax_lock_date(self)` (account_move_line.py:1912).
    pub async fn _check_tax_lock_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let move_recs = line.recs("move_id").await?;
            if move_recs.get("state").await? != v!("posted") {
                continue;
            }
            // violated_lock_dates = move.company_id._get_lock_date_violations(
            //     move.date, fiscalyear=False, sale=False, purchase=False, tax=True, hard=True)
            //   (company.py:830, the account `res.company` port)
            let company = move_recs.recs("company_id").await?;
            let date = move_recs.get("date").await?;
            let lock_kwargs = vals! {
                "fiscalyear": false,
                "sale": false,
                "purchase": false,
                "tax": true,
                "hard": true,
            };
            let violated_lock_dates = ret_value(
                company.call("_get_lock_date_violations", &[date], &lock_kwargs).await?,
                "res.company._get_lock_date_violations",
            )?;
            if violated_lock_dates.is_truthy() {
                let affects_tax_report = ret_value(
                    line.call("_affect_tax_report", &[], &Object::new()).await?,
                    "_affect_tax_report",
                )?;
                if affects_tax_report.is_truthy() {
                    // self.env['res.company']._format_lock_dates(violated_lock_dates)
                    //   (company.py:868)
                    let lock_date_info = ret_value(
                        recs.model("res.company")
                            .call("_format_lock_dates", &[violated_lock_dates], &Object::new())
                            .await?,
                        "res.company._format_lock_dates",
                    )?
                    .to_string();
                    return Err(OdooError::user(format!(
                        "The operation is refused as it would impact an already issued tax statement. \
                         Please change the journal entry date or the following lock dates to proceed: \
                         {lock_date_info}."
                    )));
                }
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_check_reconciliation(self)` (account_move_line.py:1931).
    pub async fn _check_reconciliation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs
            .filtered(|x| {
                Box::pin(async move { Ok(x.get("parent_state").await? == v!("posted")) })
            })
            .await?
            .iter()
        {
            if !line.recs("matched_debit_ids").await?.is_empty()
                || !line.recs("matched_credit_ids").await?.is_empty()
            {
                let move_recs = line.recs("move_id").await?;
                // _("You cannot do this modification on a reconciled journal entry. "
                //    "You can just change some non legal fields or you must unreconcile first.\n"
                //    "Journal Entry (id): %(entry)s (%(id)s)", entry=..., id=...)
                return Err(OdooError::user(format!(
                    "You cannot do this modification on a reconciled journal entry. You can just change \
                     some non legal fields or you must unreconcile first.\nJournal Entry (id): {} ({})",
                    move_recs.get("name").await?.to_string(),
                    move_recs.get("id").await?.to_string(),
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_caba_non_caba_shared_tags(self)` (account_move_line.py:1939),
    /// `@api.constrains('tax_ids', 'tax_repartition_line_id')`: When mixing
    /// cash basis and non cash basis taxes, it is important that those taxes
    /// don't share tags on the repartition creating a single
    /// account.move.line.
    ///
    /// Shared tags in this context cannot work, as the tags would need to be
    /// present on both the invoice and cash basis move, leading to the same
    /// base amount to be taken into account twice; which is wrong. This is why
    /// we don't support that. A workaround may be provided by the use of a
    /// group of taxes, whose children are type_tax_use=None, and only one of
    /// them uses the common tag.
    ///
    /// Note that taxes of the same exigibility are allowed to share tags.
    pub async fn _check_caba_non_caba_shared_tags(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        // def get_base_repartition(base_aml, taxes):
        //     if not taxes:
        //         return self.env['account.tax.repartition.line']
        //     is_refund = base_aml.is_refund
        //     repartition_field = is_refund and 'refund_repartition_line_ids' or 'invoice_repartition_line_ids'
        //     return taxes.mapped(repartition_field)
        let get_base_repartition = |aml: Records, taxes: Records| -> BoxedFuture<'static, OdooResult<Records>> {
            Box::pin(async move {
                if taxes.is_empty() {
                    return Ok(aml.model("account.tax.repartition.line").browse(()));
                }
                let is_refund = aml.get("is_refund").await?.is_truthy();
                let repartition_field = if is_refund {
                    "refund_repartition_line_ids"
                } else {
                    "invoice_repartition_line_ids"
                };
                taxes.mapped_recs(repartition_field).await
            })
        };
        for aml in recs.iter() {
            // caba_taxes = aml.tax_ids.filtered(lambda x: x.tax_exigibility == 'on_payment')
            let tax_ids = aml.recs("tax_ids").await?;
            let caba_taxes = tax_ids
                .filtered(|x| {
                    Box::pin(async move { Ok(x.get("tax_exigibility").await? == v!("on_payment")) })
                })
                .await?;
            // non_caba_taxes = aml.tax_ids - caba_taxes
            let non_caba_taxes = tax_ids.difference(&caba_taxes)?;

            let caba_base_tags = get_base_repartition(aml.clone(), caba_taxes.clone())
                .await?
                .filtered(|x| {
                    Box::pin(async move { Ok(x.get("repartition_type").await? == v!("base")) })
                })
                .await?
                .mapped_recs("tag_ids")
                .await?;
            let non_caba_base_tags = get_base_repartition(aml.clone(), non_caba_taxes.clone())
                .await?
                .filtered(|x| {
                    Box::pin(async move { Ok(x.get("repartition_type").await? == v!("base")) })
                })
                .await?
                .mapped_recs("tag_ids")
                .await?;

            let mut common_tags = caba_base_tags.intersect(&non_caba_base_tags)?;

            if common_tags.is_empty() {
                // When a tax is affecting another one with different tax
                // exigibility, tags cannot be shared either.
                let tax_repartition_line = aml.recs("tax_repartition_line_id").await?;
                let tax_tags = tax_repartition_line.mapped_recs("tag_ids").await?;
                // comparison_tags = non_caba_base_tags
                //     if aml.tax_repartition_line_id.tax_id.tax_exigibility == 'on_payment'
                //     else caba_base_tags
                let tax_exigibility = tax_repartition_line
                    .recs("tax_id")
                    .await?
                    .get("tax_exigibility")
                    .await?;
                let comparison_tags = if tax_exigibility == v!("on_payment") {
                    &non_caba_base_tags
                } else {
                    &caba_base_tags
                };
                common_tags = tax_tags.intersect(comparison_tags)?;
            }

            if !common_tags.is_empty() {
                return Err(OdooError::validation(
                    "Taxes exigible on payment and on invoice cannot be mixed on the same journal item \
                     if they share some tag.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

/// A boxed future helper (the `get_base_repartition` closure needs a nameable
/// future type; see the status file).
pub(crate) type BoxedFuture<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

method! {
    /// `_constrains_matching_number(self)` (account_move_line.py:1980),
    /// `@api.constrains('matching_number', 'matched_debit_ids', 'matched_credit_ids',
    /// 'full_reconcile_id')`.
    pub async fn _constrains_matching_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let matching_number = line.get("matching_number").await?;
            if matching_number.is_truthy() {
                let matching_number = matching_number.to_string();
                if !MATCHING_NUMBER_RE.is_match(&matching_number) {
                    // raise Exception("Invalid matching number format")
                    return Err(OdooError::internal("Invalid matching number format"));
                } else if matching_number.starts_with('I')
                    && (!line.recs("matched_debit_ids").await?.is_empty()
                        || !line.recs("matched_credit_ids").await?.is_empty())
                {
                    return Err(OdooError::validation(
                        "A temporary number can not be used in a real matching",
                    ));
                } else if matching_number.starts_with('P')
                    && line.recs("matched_debit_ids").await?.is_empty()
                    && line.recs("matched_credit_ids").await?.is_empty()
                {
                    return Err(OdooError::internal("Should have partials"));
                } else if matching_number.starts_with('P')
                    && !line.recs("full_reconcile_id").await?.is_empty()
                {
                    return Err(OdooError::internal("Should not be partial number"));
                } else if py_isdecimal(&matching_number)
                    && line.recs("full_reconcile_id").await?.is_empty()
                {
                    return Err(OdooError::internal("Should not be full number"));
                } else if !line.recs("full_reconcile_id").await?.is_empty() {
                    let full_reconcile_id = line.recs("full_reconcile_id").await?.get("id").await?.to_string();
                    if matching_number != full_reconcile_id {
                        return Err(OdooError::internal("Matching number should be the full reconcile"));
                    }
                }
            } else if !line.recs("matched_debit_ids").await?.is_empty()
                || !line.recs("matched_credit_ids").await?.is_empty()
            {
                return Err(OdooError::internal("Should have number"));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_constrains_deductible_percentage(self)` (account_move_line.py:1999),
    /// `@api.constrains('deductible_percentage')`.
    pub async fn _constrains_deductible_percentage(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            let percentage = line.get("deductible_percentage").await?.to_f64().unwrap_or(0.0);
            // if not line.move_id.is_purchase_document(include_receipts=True)
            //        and float_compare(line.deductible_percentage, 1, precision_digits=4):
            let is_purchase = is_purchase_document(&line.recs("move_id").await?, true).await?;
            if !is_purchase && float_compare(percentage, 1.0, 4) != 0 {
                return Err(OdooError::validation(
                    "Only vendor bills allow for deductibility of product/services.",
                ));
            }
            if percentage < 0.0 || percentage > 1.0 {
                return Err(OdooError::validation(
                    "The deductibility percentage must be between 0% and 100%",
                ));
            }
        }
        Ok(Ret::None)
    }
}
