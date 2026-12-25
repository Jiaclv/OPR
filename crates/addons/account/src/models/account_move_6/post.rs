//! `_post` and the sequence bookkeeping of
//! `odoo/addons/account/models/account_move.py` lines 6232-6617 (unit
//! account-mdl-account_move_6): `_post`, the deprecated
//! `_set_next_made_sequence_gap`, `_get_sequence_suffix` and
//! `_update_sequence_made_gap`.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields_temporal::{date_context_today, date_today};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::utils::SUPERUSER_ID;
use odoo_tools::float_utils::float_compare;
use odoo_tools::sql::{SQL, SqlArg};

use super::util::{
    call_bool, call_value, date_of_value, db_id, float_or_zero, format_date_naive,
    format_lang_with_currency, get_lang, id_value, ids_param, into_recs, into_value,
};

/// Python `validation_msgs.add(msg)`: the set keeps a repeated message once;
/// the port keeps the insertion order (the Python join order is unspecified).
fn add_validation(msgs: &mut Vec<String>, msg: String) {
    if !msgs.contains(&msg) {
        msgs.push(msg);
    }
}

// ---------------------------------------------------------------------------
// `_post` (account_move.py:6232-6505)
// ---------------------------------------------------------------------------

method! {
    /// `_post(self, soft=True)`: post/validate the documents.
    ///
    /// Posting the documents will give it a number, and check that the
    /// document is complete (some fields might not be required if not posted
    /// but are required otherwise). If the journal is locked with a hash
    /// table, it will be impossible to change some fields afterwards.
    ///
    /// :param bool soft: if True, future documents are not immediately posted,
    ///     but are set to be auto posted automatically at the set accounting
    ///     date. Nothing will be performed on those documents before the
    ///     accounting date.
    /// :returns: the Model<account.move> documents that have been posted
    ///     (account_move.py:6232)
    pub(crate) async fn _post(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let soft: bool = p.get("soft", true)?;
        p.done()?;
        if !recs.env().su()
            && !call_bool(&recs.env().user(), "has_group", &[v!("account.group_account_invoice")], &Object::new()).await?
        {
            return Err(OdooError::access("You don't have the access rights to post an invoice."));
        }

        // Avoid marking is_manually_modified as True when posting an invoice
        let recs = recs.with_context(vals! {"skip_is_manually_modified": true});

        let mut validation_msgs: Vec<String> = Vec::new();

        for invoice in recs
            .filtered(|move_| {
                Box::pin(async move {
                    Ok(call_bool(move_, "is_invoice", &[v!(true)], &Object::new()).await?)
                })
            })
            .await?
            .iter()
        {
            let quick_edit_total_amount = invoice.get("quick_edit_total_amount").await?;
            if invoice.get("quick_edit_mode").await?.is_truthy() && quick_edit_total_amount.is_truthy() {
                let currency = invoice.recs("currency_id").await?;
                let compared = float_or_zero(
                    &call_value(
                        &currency,
                        "compare_amounts",
                        &[quick_edit_total_amount.clone(), invoice.get("amount_total").await?],
                        &Object::new(),
                    )
                    .await?,
                );
                if compared != 0.0 {
                    add_validation(&mut validation_msgs, format!(
                        "The current total is {} but the expected total is {}. In order to post \
                         the invoice/bill, you can adjust its lines or the expected Total (tax inc.).",
                        format_lang_with_currency(&recs, float_or_zero(&invoice.get("amount_total").await?), &currency).await?,
                        format_lang_with_currency(&recs, float_or_zero(&quick_edit_total_amount), &currency).await?,
                    ));
                }
            }
            let partner_bank_id = invoice.recs("partner_bank_id").await?;
            if !partner_bank_id.is_empty() && !partner_bank_id.get("active").await?.is_truthy() {
                add_validation(
                    &mut validation_msgs,
                    "The recipient bank account linked to this invoice is archived.\n\
                     So you cannot confirm the invoice."
                        .to_string(),
                );
            }
            if !partner_bank_id.is_empty()
                && call_bool(&invoice, "is_inbound", &[], &Object::new()).await?
                && !partner_bank_id.get("allow_out_payment").await?.is_truthy()
            {
                let env_user = recs.env().user();
                let user_id = env_user.id()?;
                let is_superuser = matches!(user_id, Id::Db(id) if id == SUPERUSER_ID)
                    || call_bool(&env_user, "has_group", &[v!("base.group_public")], &Object::new()).await?
                    || call_bool(&env_user, "has_group", &[v!("base.group_portal")], &Object::new()).await?;
                if is_superuser {
                    // Do not block in case of automated flows, simply remove the information
                    invoice.set("partner_bank_id", Value::Bool(false)).await?;
                } else if call_bool(&partner_bank_id, "_user_can_trust", &[], &Object::new()).await? {
                    return Err(OdooError::RedirectWarning {
                        message: format!(
                            "The company bank account ({}) linked to this invoice is not \
                             trusted. Go to the Bank Settings, double-check that it is yours \
                             or correct the number, and click on Trust Bank Account to trust it.",
                            partner_bank_id.get("display_name").await?.to_string(),
                        ),
                        action: into_value(
                            partner_bank_id.call("_get_records_action", &[], &Object::new()).await?,
                        ),
                        button_text: "Bank settings".to_string(),
                        additional_context: Value::Null,
                    });
                } else {
                    return Err(OdooError::user(
                        "The bank account of your company is not trusted. Please ask an \
                         admin or someone with approval rights to check it.",
                    ));
                }
            }
            let currency = invoice.recs("currency_id").await?;
            if float_compare(
                float_or_zero(&invoice.get("amount_total").await?),
                0.0,
                None,
                Some(float_or_zero(&currency.get("rounding").await?)),
            )? < 0
            {
                add_validation(
                    &mut validation_msgs,
                    "You cannot validate an invoice with a negative total amount. \
                     You should create a credit note instead. \
                     Use the action menu to transform it into a credit note or refund."
                        .to_string(),
                );
            }

            if invoice.recs("partner_id").await?.is_empty() {
                if call_bool(&invoice, "is_sale_document", &[], &Object::new()).await? {
                    add_validation(
                        &mut validation_msgs,
                        "The 'Customer' field is required to validate the invoice.\n\
                         You probably don't want to explain to your auditor that you invoiced an \
                         invisible man :)"
                            .to_string(),
                    );
                } else if call_bool(&invoice, "is_purchase_document", &[], &Object::new()).await? {
                    add_validation(
                        &mut validation_msgs,
                        "The field 'Vendor' is required, please complete it to validate the Vendor Bill."
                            .to_string(),
                    );
                }
            }

            // Handle case when the invoice_date is not set. In that case, the
            // invoice_date is set at today and then, lines are recomputed
            // accordingly (if the user didnt' change the rate manually)
            if date_of_value(&invoice.get("invoice_date").await?)?.is_none() {
                let receipts = v!(true);
                if call_bool(&invoice, "is_sale_document", &[receipts.clone()], &Object::new()).await? {
                    // Float compare is used to avoid rounding error forcing is_manual_rate.
                    let expected_rate = call_value(
                        &invoice,
                        "_get_expected_currency_rate_at",
                        &[call_value(&invoice, "_get_default_currency_rate_date", &[], &Object::new()).await?],
                        &Object::new(),
                    )
                    .await?;
                    let is_manual_rate = float_compare(
                        float_or_zero(&invoice.get("invoice_currency_rate").await?),
                        float_or_zero(&expected_rate),
                        Some(9),
                        None,
                    )?;
                    let set_date = || set_invoice_date_today(&recs, &invoice);
                    if is_manual_rate != 0 {
                        // with self.env.protecting([self._fields['invoice_currency_rate']], invoice):
                        let field = recs.class().get_field("invoice_currency_rate")?.clone();
                        recs.env().protecting(vec![(vec![field], invoice.clone())], set_date).await?;
                    } else {
                        // the Python `nullcontext()` branch
                        set_date().await?;
                    }
                } else if call_bool(&invoice, "is_purchase_document", &[receipts], &Object::new()).await? {
                    add_validation(
                        &mut validation_msgs,
                        "The Bill/Refund date is required to validate this document.".to_string(),
                    );
                }
            }
        }

        for move_ in recs.iter() {
            call_value(
                &move_.recs("line_ids").await?,
                "_check_constrains_account_id_journal_id",
                &[],
                &Object::new(),
            )
            .await?;
            let state = move_.get("state").await?.to_string();
            if state == "posted" || state == "cancel" {
                add_validation(&mut validation_msgs, format!(
                    "The entry {} (id {}) must be in draft.",
                    move_.get("name").await?.to_string(),
                    move_.id()?.to_value().to_string(),
                ));
            }
            let lines = if call_bool(&move_, "is_invoice", &[v!(true)], &Object::new()).await? {
                move_.recs("invoice_line_ids").await?
            } else {
                move_.recs("line_ids").await?
            };
            let content_lines = lines
                .filtered(|line| {
                    Box::pin(async move {
                        Ok(!matches!(
                            line.get("display_type").await?.as_str(),
                            Some("line_section") | Some("line_subsection") | Some("line_note")
                        ))
                    })
                })
                .await?;
            if content_lines.is_empty() {
                add_validation(&mut validation_msgs, "Even magicians can't post nothing!".to_string());
            }
            let today = date_context_today(&recs, None).await?;
            let auto_post = move_.get("auto_post").await?.to_string();
            let move_date = date_of_value(&move_.get("date").await?)?;
            if !soft && auto_post != "no" && move_date.map(|date| date > today).unwrap_or(false) {
                let date_msg = match move_date {
                    Some(date) => date.format(&get_lang(&recs).await?.date_format).to_string(),
                    None => String::new(),
                };
                add_validation(
                    &mut validation_msgs,
                    format!("This move is configured to be auto-posted on {date_msg}"),
                );
            }
            let journal = move_.recs("journal_id").await?;
            if !journal.get("active").await?.is_truthy() {
                add_validation(&mut validation_msgs, format!(
                    "You cannot post an entry in an archived journal ({})",
                    journal.get("display_name").await?.to_string(),
                ));
            }
            if move_.get("display_inactive_currency_warning").await?.is_truthy() {
                add_validation(&mut validation_msgs, format!(
                    "You cannot validate a document with an inactive currency: {}",
                    move_.recs("currency_id").await?.get("name").await?.to_string(),
                ));
            }

            if !move_
                .recs("line_ids")
                .await?
                .recs("account_id")
                .await?
                .filtered(|account| {
                    Box::pin(async move { Ok(!account.get("active").await?.is_truthy()) })
                })
                .await?
                .is_empty()
                && recs.env().context().get("skip_account_deprecation_check").map(Value::is_truthy) != Some(true)
            {
                add_validation(
                    &mut validation_msgs,
                    "A line of this move is using a archived account, you cannot post it.".to_string(),
                );
            }

            let move_company_and_parents = move_.recs("company_id").await?.sudo(true).recs("parent_ids").await?;
            let mismatched_accounts = move_
                .recs("line_ids")
                .await?
                .mapped_recs("account_id")
                .await?
                .filtered(|account| {
                    let parents = move_company_and_parents.clone();
                    Box::pin(async move {
                        let company_ids = account.sudo(true).recs("company_ids").await?;
                        Ok(parents.intersect(&company_ids)?.is_empty())
                    })
                })
                .await?;
            if !mismatched_accounts.is_empty() {
                let names = mismatched_accounts.mapped("display_name").await?;
                add_validation(&mut validation_msgs, format!(
                    "The entry is using accounts ({}) from a different company.",
                    odoo_tools::i18n::format_list(&Value::Null, &names, "standard", None)?,
                ));
            }

            let move_taxes = move_
                .recs("line_ids")
                .await?
                .recs("tax_ids")
                .await?
                .union_one(&move_.recs("line_ids").await?.recs("tax_line_id").await?)?;
            let mismatched_taxes = move_taxes
                .filtered(|tax| {
                    let parents = move_company_and_parents.clone();
                    Box::pin(async move {
                        let company = tax.sudo(true).recs("company_id").await?;
                        Ok(!parents.contains(&company)?)
                    })
                })
                .await?;
            if !mismatched_taxes.is_empty() {
                let names = mismatched_taxes.mapped("display_name").await?;
                add_validation(&mut validation_msgs, format!(
                    "The entry is using taxes ({}) from a different company.",
                    odoo_tools::i18n::format_list(&Value::Null, &names, "standard", None)?,
                ));
            }
        }

        if !validation_msgs.is_empty() {
            return Err(OdooError::user(validation_msgs.join("\n")));
        }

        // self.line_ids.sudo().with_context(active_test=False)
        //     .distribution_analytic_account_ids.filtered(lambda a: not a.active)
        let inactive_analytic_ids = recs
            .recs("line_ids")
            .await?
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .recs("distribution_analytic_account_ids")
            .await?
            .filtered(|a| Box::pin(async move { Ok(!a.get("active").await?.is_truthy()) }))
            .await?;
        if !inactive_analytic_ids.is_empty() {
            let names = inactive_analytic_ids
                .mapped("name")
                .await?
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::user(format!(
                "You cannot post an entry with an archived analytic account: {names}"
            )));
        }

        let mut to_post = recs.clone();
        let mut future_moves: Option<Records> = None;
        if soft {
            let moves = recs
                .filtered(|move_| {
                    Box::pin(async move {
                        let date = date_of_value(&move_.get("date").await?)?;
                        Ok(date.map(|date| date > date_today()).unwrap_or(false))
                    })
                })
                .await?;
            for move_ in moves.iter() {
                if move_.get("auto_post").await?.as_str() == Some("no") {
                    move_.set("auto_post", "at_date").await?;
                }
                let date = date_of_value(&move_.get("date").await?)?;
                let msg = match date {
                    Some(date) => format!(
                        "This move will be posted at the accounting date: {}",
                        format_date_naive(&recs, date).await?,
                    ),
                    None => "This move will be posted at the accounting date: ".to_string(),
                };
                call_value(&move_, "message_post", &[], &vals! {"body": msg}).await?;
            }
            to_post = recs.difference(&moves)?;
            future_moves = Some(moves);
        }

        for move_ in to_post.iter() {
            let affects_tax_report = call_bool(&move_, "_affect_tax_report", &[], &Object::new()).await?;
            let lock_dates = call_value(
                &move_,
                "_get_violated_lock_dates",
                &[move_.get("date").await?, Value::Bool(affects_tax_report)],
                &Object::new(),
            )
            .await?;
            if lock_dates.is_truthy() {
                let accounting_date = call_value(
                    &move_,
                    "_get_accounting_date",
                    &[
                        call_value(&move_, "_get_accounting_date_source", &[], &Object::new()).await?,
                        Value::Bool(affects_tax_report),
                    ],
                    &vals! {"lock_dates": lock_dates},
                )
                .await?;
                move_.set("date", accounting_date).await?;
            }
        }

        // Create the analytic lines in batch is faster as it leads to less cache invalidation.
        call_value(&to_post.recs("line_ids").await?, "_create_analytic_lines", &[], &Object::new()).await?;

        // Trigger copying for recurring invoices
        if recs.env().context().get("skip_recurring_copy").map(Value::is_truthy) != Some(true) {
            let recurring = to_post
                .filtered(|m| {
                    Box::pin(async move {
                        Ok(!matches!(m.get("auto_post").await?.as_str(), Some("no") | Some("at_date")))
                    })
                })
                .await?;
            call_value(&recurring, "_copy_recurring_entries", &[], &Object::new()).await?;
        }

        for invoice in to_post.iter() {
            // Fix inconsistencies that may occure if the OCR has been editing
            // the invoice at the same time of a user. We force the partner on
            // the lines to be the same as the one on the move, because that's
            // the only one the user can see/edit.
            let wrong_lines = recs_of_wrong_lines(
                call_value(&invoice, "_get_lines_with_wrong_partner", &[], &Object::new()).await?,
                &recs,
            )?;
            if !wrong_lines.is_empty() {
                wrong_lines
                    .write(vals! {"partner_id": id_value(&invoice.recs("commercial_partner_id").await?)?})
                    .await?;
            }
        }

        // reconcile if state is in draft and move has reversal_entry_id set
        let draft_reverse_moves = to_post
            .filtered(|move_| {
                Box::pin(async move {
                    let reversed_entry = move_.recs("reversed_entry_id").await?;
                    Ok(!reversed_entry.is_empty()
                        && reversed_entry.get("state").await?.as_str() == Some("posted"))
                })
            })
            .await?;

        // Store the accounts that were previously reconciled for automatic reconciliation
        let mut account_ids_to_reconcile: HashSet<i64> = HashSet::new();
        if !draft_reverse_moves.is_empty() {
            let lines = draft_reverse_moves
                .recs("reversed_entry_id")
                .await?
                .recs("line_ids")
                .await?
                .concat_one(&draft_reverse_moves.recs("line_ids").await?)?;
            account_ids_to_reconcile = lines
                .filtered_field("reconciled")
                .await?
                .mapped_recs("account_id")
                .await?
                .ids()
                .iter()
                .filter_map(|id| id.as_i64())
                .collect();
            if recs.env().context().get("move_reverse_cancel").map(Value::is_truthy) == Some(true) {
                call_value(
                    &draft_reverse_moves.recs("reversed_entry_id").await?.recs("line_ids").await?,
                    "remove_move_reconcile",
                    &[],
                    &Object::new(),
                )
                .await?;
            }
        }

        // deal with the eventually related draft moves to the ones we want to post
        let mut partials_to_unlink = recs.model("account.partial.reconcile").browse(());

        // Python reads the `move` name still bound by the last `for move in ...`
        // loop above: the last future move when the soft path iterated one,
        // else the last move of `self`.
        let stale_move: Option<Records> = match &future_moves {
            Some(future_moves) if !future_moves.is_empty() => future_moves.iter().last(),
            _ => recs.iter().last(),
        };

        for aml in recs.recs("line_ids").await?.iter() {
            for (partials, counterpart_field) in [
                (aml.recs("matched_debit_ids").await?, "debit_move_id"),
                (aml.recs("matched_credit_ids").await?, "credit_move_id"),
            ] {
                for partial in partials.iter() {
                    // counterpart_move = partial[counterpart_field].move_id
                    let counterpart_line = aml
                        .model("account.move.line")
                        .browse(partial.get(counterpart_field).await?.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default());
                    let counterpart_move = counterpart_line.recs("move_id").await?;
                    if counterpart_move.get("state").await?.as_str() == Some("posted")
                        || to_post.contains(&counterpart_move)?
                    {
                        let exchange_move_id = partial.recs("exchange_move_id").await?;
                        if !exchange_move_id.is_empty() {
                            to_post = to_post.union_one(&exchange_move_id)?;
                            // If the draft invoice changed since it was
                            // reconciled, in a way that would affect the
                            // exchange diff, any existing reconcilation and
                            // draft exchange move would be deleted already (to
                            // force the user to re-do the reconciliation).
                            // This is ensured by the the checks in
                            // env['account.move.line'].write():
                            //     see env[account.move.line]._get_lock_date_protected_fields()['reconciliation']
                        }

                        let draft_caba_vals =
                            call_value(&partial, "_get_draft_caba_move_vals", &[], &Object::new()).await?;
                        if !draft_caba_vals.py_eq(&partial.get("draft_caba_move_vals").await?) {
                            // draft invoice changed since it was reconciled,
                            // the cash basis entry isn't correct anymore and
                            // the user has to re-do the reconciliation.
                            // Existing draft cash basis move will be unlinked
                            partials_to_unlink = partials_to_unlink.union_one(&partial)?;
                        } else {
                            // elif move.tax_cash_basis_created_move_ids:
                            //     to_post |= move.tax_cash_basis_created_move_ids.filtered(
                            //         lambda m: m.tax_cash_basis_rec_id == partial)
                            // elif counterpart_move.tax_cash_basis_created_move_ids:
                            //     to_post |= counterpart_move.tax_cash_basis_created_move_ids.filtered(...)
                            let created = match &stale_move {
                                Some(move_) => {
                                    let created = move_.recs("tax_cash_basis_created_move_ids").await?;
                                    if created.is_empty() {
                                        counterpart_move.recs("tax_cash_basis_created_move_ids").await?
                                    } else {
                                        created
                                    }
                                }
                                None => counterpart_move.recs("tax_cash_basis_created_move_ids").await?,
                            };
                            let matching = created
                                .filtered(|m| {
                                    let partial = partial.clone();
                                    Box::pin(async move {
                                        Ok(m.recs("tax_cash_basis_rec_id").await? == partial)
                                    })
                                })
                                .await?;
                            to_post = to_post.union_one(&matching)?;
                        }
                    }
                }
            }
        }

        if !partials_to_unlink.is_empty() {
            partials_to_unlink.unlink().await?;
        }

        to_post.write(vals! {"state": "posted", "posted_before": true}).await?;

        call_value(&to_post, "_update_standard_price", &[], &Object::new()).await?;
        call_value(&to_post, "_update_qty_available", &[], &Object::new()).await?;

        if recs.env().context().get("move_reverse_cancel").map(Value::is_truthy) != Some(true) {
            call_value(&to_post, "_create_cogs_lines", &[], &Object::new()).await?;
        }

        if !call_bool(
            &recs.env().user(),
            "has_group",
            &[v!("account.group_partial_purchase_deductibility")],
            &Object::new(),
        )
        .await?
            && !recs
                .filtered(|move_| {
                    Box::pin(async move {
                        if move_.get("move_type").await?.as_str() != Some("in_invoice") {
                            return Ok(false);
                        }
                        let deductible = move_
                            .recs("invoice_line_ids")
                            .await?
                            .filtered(|l| {
                                Box::pin(async move {
                                    Ok(l.get("deductible_percentage").await?.to_f64() != Some(1.0))
                                })
                            })
                            .await?;
                        Ok(!deductible.is_empty())
                    })
                })
                .await?
                .is_empty()
        {
            // self.env.user.sudo().group_ids = [Command.link(
            //     self.env.ref('account.group_partial_purchase_deductibility').id)]
            let group = recs
                .env()
                .ref_("account.group_partial_purchase_deductibility", true)
                .await?
                .ok_or_else(|| {
                    OdooError::internal(
                        "No record found for unique ID 'account.group_partial_purchase_deductibility'. \
                         It may have been deleted.",
                    )
                })?;
            let group_id = id_value(&group)?;
            recs.env()
                .user()
                .sudo(true)
                .set(
                    "group_ids",
                    Value::from_vec([Value::Tuple(vec![Value::Int(Command::Link.code()), group_id])]),
                )
                .await?;
        }

        // Add the move number to the non_deductible lines for easier auditing
        let non_deductible_lines = recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                Box::pin(async move {
                    Ok(matches!(
                        line.get("display_type").await?.as_str(),
                        Some("non_deductible_product_total") | Some("non_deductible_tax")
                    ))
                })
            })
            .await?;
        if !non_deductible_lines.is_empty() {
            for line in non_deductible_lines.iter() {
                let move_name = line.recs("move_id").await?.get("name").await?.to_string();
                let name =
                    if line.get("display_type").await?.as_str() == Some("non_deductible_product_total") {
                        format!("{move_name} - private part")
                    } else {
                        format!("{move_name} - private part (taxes)")
                    };
                line.set("name", name).await?;
            }
        }

        // Reconcile moves in self and reverse moves
        let mut reconciliation_plan: Vec<Records> = Vec::new();
        let reversed = draft_reverse_moves.recs("reversed_entry_id").await?;
        for (move_, reverse_move) in reversed.iter().zip(draft_reverse_moves.iter()) {
            let lines = move_
                .recs("line_ids")
                .await?
                .concat_one(&reverse_move.recs("line_ids").await?)?;
            let filtered = lines
                .filtered(|l| {
                    let account_ids = account_ids_to_reconcile.clone();
                    Box::pin(async move {
                        if l.get("reconciled").await?.is_truthy() {
                            return Ok(false);
                        }
                        if call_bool(&l, "is_account_reconcile", &[], &Object::new()).await? {
                            return Ok(true);
                        }
                        let account_id = l.recs("account_id").await?.id()?;
                        if account_id.as_i64().map(|id| account_ids.contains(&id)).unwrap_or(false) {
                            return Ok(true);
                        }
                        // l.tax_line_id.cash_basis_transition_account_id — CABA tax lines
                        Ok(!l.recs("tax_line_id")
                            .await?
                            .recs("cash_basis_transition_account_id")
                            .await?
                            .is_empty())
                    })
                })
                .await?;
            // .grouped(lambda l: (l.account_id, l.currency_id, l.tax_line_id))
            let groups = filtered
                .grouped(|l| {
                    Box::pin(async move {
                        Ok(Value::Tuple(vec![
                            l.get("account_id").await?,
                            l.get("currency_id").await?,
                            l.get("tax_line_id").await?,
                        ]))
                    })
                })
                .await?;
            for (_key, (_value, group_recs)) in groups {
                reconciliation_plan.push(group_recs);
            }
        }
        // self.env['account.move.line'].with_context(...)._reconcile_plan(reconciliation_plan)
        // — Python passes a list of recordsets; through a dynamic call they
        // travel as the RPC shape, a list of id lists (see the status file).
        let mut plan: Vec<Value> = Vec::with_capacity(reconciliation_plan.len());
        for group in &reconciliation_plan {
            let mut ids = Vec::with_capacity(group.len());
            for id in group.ids() {
                ids.push(Value::Int(db_id(id)?));
            }
            plan.push(Value::Array(ids));
        }
        call_value(
            &recs.model("account.move.line").with_context(vals! {
                "move_reverse_cancel": recs.env().context().get("move_reverse_cancel").cloned().unwrap_or(Value::Bool(false)),
            }),
            "_reconcile_plan",
            &[Value::Array(plan)],
            &Object::new(),
        )
        .await?;
        call_value(&to_post.recs("line_ids").await?, "_reconcile_marked", &[], &Object::new()).await?;

        let mut customer_count: Vec<(String, Records, i64)> = Vec::new();
        let mut supplier_count: Vec<(String, Records, i64)> = Vec::new();
        for invoice in to_post.iter() {
            if call_bool(&invoice, "is_sale_document", &[], &Object::new()).await? {
                bump_rank_count(&mut customer_count, &invoice.recs("partner_id").await?)?;
            } else if call_bool(&invoice, "is_purchase_document", &[], &Object::new()).await? {
                bump_rank_count(&mut supplier_count, &invoice.recs("partner_id").await?)?;
            } else if invoice.get("move_type").await?.as_str() == Some("entry") {
                let sale_amls = invoice
                    .recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move {
                            Ok(!line.recs("partner_id").await?.is_empty()
                                && line.recs("account_id").await?.get("account_type").await?.as_str()
                                    == Some("asset_receivable"))
                        })
                    })
                    .await?;
                for partner in sale_amls.mapped_recs("partner_id").await?.iter() {
                    bump_rank_count(&mut customer_count, &partner)?;
                }
                let purchase_amls = invoice
                    .recs("line_ids")
                    .await?
                    .filtered(|line| {
                        Box::pin(async move {
                            Ok(!line.recs("partner_id").await?.is_empty()
                                && line.recs("account_id").await?.get("account_type").await?.as_str()
                                    == Some("liability_payable"))
                        })
                    })
                    .await?;
                for partner in purchase_amls.mapped_recs("partner_id").await?.iter() {
                    bump_rank_count(&mut supplier_count, &partner)?;
                }
            }
        }
        for (_key, partner, count) in &customer_count {
            let union = partner.union_one(&partner.recs("commercial_partner_id").await?)?;
            call_value(&union, "_increase_rank", &[v!("customer_rank"), Value::Int(*count)], &Object::new()).await?;
        }
        for (_key, partner, count) in &supplier_count {
            let union = partner.union_one(&partner.recs("commercial_partner_id").await?)?;
            call_value(&union, "_increase_rank", &[v!("supplier_rank"), Value::Int(*count)], &Object::new()).await?;
        }

        // Trigger action for paid invoices if amount is zero
        let paid_hook_moves = to_post
            .filtered(|m| {
                Box::pin(async move {
                    Ok(call_bool(m, "is_invoice", &[v!(true)], &Object::new()).await?
                        && call_bool(
                            &m.recs("currency_id").await?,
                            "is_zero",
                            &[m.get("amount_total").await?],
                            &Object::new(),
                        )
                        .await?)
                })
            })
            .await?;
        call_value(&paid_hook_moves, "_invoice_paid_hook", &[], &Object::new()).await?;

        Ok(to_post.into())
    }
}

/// `invoice.invoice_date = fields.Date.context_today(self)` — the body the
/// Python `with protecting(...)` block runs.
async fn set_invoice_date_today(recs: &Records, invoice: &Records) -> OdooResult<()> {
    let invoice = invoice.clone();
    invoice
        .set("invoice_date", Value::Date(date_context_today(recs, None).await?))
        .await
}

/// `wrong_lines = invoice._get_lines_with_wrong_partner()`: the recordset a
/// `Value` result stands for.
fn recs_of_wrong_lines(value: Value, recs: &Records) -> OdooResult<Records> {
    into_recs(odoo_orm::method::Ret::Value(value), &recs.model("account.move.line"))
}

/// `customer_count[partner] += 1`: Python keys the defaultdict by the partner
/// recordset (a dict, insertion order preserved); the port keys by the
/// canonical id value and keeps the recordset next to the count.
fn bump_rank_count(map: &mut Vec<(String, Records, i64)>, partner: &Records) -> OdooResult<()> {
    let key = id_value(partner)?.to_json().to_string();
    if let Some((_, _, count)) = map.iter_mut().find(|(entry_key, _, _)| *entry_key == key) {
        *count += 1;
    } else {
        map.push((key, partner.clone(), 1));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// `_set_next_made_sequence_gap` (account_move.py:6507-6509)
// ---------------------------------------------------------------------------

method! {
    /// `_set_next_made_sequence_gap(self, made_gap)` — deprecated: use
    /// `_update_sequence_made_gap` instead. (account_move.py:6507)
    pub(crate) async fn _set_next_made_sequence_gap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let made_gap: bool = p.get("made_gap", false)?;
        p.done()?;
        recs.call("_update_sequence_made_gap", &[], &vals! {"invalidate_current": made_gap}).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_get_sequence_suffix` (account_move.py:6511-6522)
// ---------------------------------------------------------------------------

method! {
    /// `_get_sequence_suffix()`: return this move's sequence suffix (the part
    /// of `name` right after the number), or '' if it doesn't have a real
    /// sequence assigned yet.
    ///
    /// Avoids calling `_get_sequence_format_param` on an unset/placeholder
    /// sequence (e.g. '/'), which some localizations treat as an unexpected
    /// format. (account_move.py:6511)
    pub(crate) async fn _get_sequence_suffix(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let name = recs.get("name").await?;
        let name = name.as_str().unwrap_or("");
        if name.is_empty() || name == "/" {
            return Ok(Value::from("").into());
        }
        // self._get_sequence_format_param(self.name)[1].get('suffix', '')
        let params = call_value(recs, "_get_sequence_format_param", &[Value::from(name)], &Object::new()).await?;
        let suffix = params
            .idx(1)
            .and_then(|format_values| format_values.as_object())
            .and_then(|format_values| format_values.get("suffix"))
            .cloned()
            .unwrap_or(Value::Bool(false));
        if suffix.is_truthy() {
            Ok(Value::from(suffix.to_string()).into())
        } else {
            Ok(Value::from("").into())
        }
    }
}

// ---------------------------------------------------------------------------
// `_update_sequence_made_gap` (account_move.py:6524-6617)
// ---------------------------------------------------------------------------

/// `check_around(previous, current, next_move)` (account_move.py:6536): check
/// for moves around `current` and return `True` if `current` made a gap.
async fn check_around(previous: &Records, current: &Records, next_move: &Records) -> OdooResult<bool> {
    let current_name = current.get("name").await?;
    if !current_name.is_truthy() || current_name.as_str() == Some("/") {
        return Ok(false);
    }
    let mut made_gap = false;
    if !previous.is_empty() {
        let previous_name = previous.get("name").await?;
        if previous_name.is_truthy() && previous_name.as_str() != Some("/") {
            let current_number = current.get("sequence_number").await?.as_i64().unwrap_or(0);
            let previous_number = previous.get("sequence_number").await?.as_i64().unwrap_or(0);
            if current_number != previous_number + 1 {
                made_gap = true;
            }
        }
    }
    // `or (next_move and current.state != 'posted' and previous.state == 'posted')`
    // — `previous.state` of an empty recordset reads falsy in Python
    if !next_move.is_empty()
        && current.get("state").await?.as_str() != Some("posted")
        && !previous.is_empty()
        && previous.get("state").await?.as_str() == Some("posted")
    {
        made_gap = true;
    }
    Ok(made_gap)
}

/// `is_computed_with_mixin(move)` (account_move.py:6547): if computed with the
/// mixin we are guaranteed to not have gaps, need to bypass to avoid
/// concurrency issues.
///
/// The check reads the `sequence.mixin` transaction cache
/// (`self._get_sequence_cache()`, `sequence_mixin.py` is ported by unit
/// account-mdl-res_currency): `cache_key = (format_string.format(**format_values,
/// seq=0), self._sequence_index and self[self._sequence_index])` is present in
/// the cache. The cache key encoding is the one `_locked_increment` writes.
async fn is_computed_with_mixin(recs: &Records, move_: &Records) -> OdooResult<bool> {
    // if not move.name or move.name == '/':
    let name = move_.get("name").await?;
    if !name.is_truthy() || name.as_str() == Some("/") {
        return Ok(false);
    }
    // format_string, format_values = move._get_sequence_format_param(move.name)
    let format_param = super::util::call_value(
        move_,
        "_get_sequence_format_param",
        &[name],
        &Object::new(),
    )
    .await?;
    let Some(parts) = format_param.as_slice() else {
        return Err(OdooError::internal("_get_sequence_format_param did not return a pair"));
    };
    let format_string = parts[0].to_string();
    let mut format_values = parts[1].as_object().cloned().unwrap_or_default();
    // format_values.pop('seq')
    format_values.shift_remove("seq");
    // cache_key = (format_string.format(**format_values, seq=0),
    //               self._sequence_index and self[self._sequence_index])
    let key_head =
        crate::models::res_currency::sequence_regex::format_sequence(&format_string, &format_values, v!(0))?;
    // `self._sequence_index` — the class attribute read through the dispatch
    let sequence_index = match recs.call("_sequence_index", &[], &Object::new()).await? {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(_) => {
            return Err(OdooError::internal("_sequence_index did not return a value"))
        }
    };
    let index_repr = if sequence_index.is_truthy() {
        recs.get(&sequence_index.to_string()).await?.py_repr()
    } else {
        Value::Bool(false).py_repr()
    };
    let cache_key = format!("{key_head}\u{1}{index_repr}");
    // return sequence_mixin_cache.get(cache_key) is not None
    let cache = recs.env().cr().cache.lock().unwrap_or_else(|p| p.into_inner());
    let in_cache = cache
        .get(crate::models::res_currency::sequence_methods::SEQUENCE_CACHE_KEY)
        .and_then(Value::as_object)
        .map(|object| object.contains_key(&cache_key))
        .unwrap_or(false);
    Ok(in_cache)
}

method! {
    /// `_update_sequence_made_gap(self, invalidate_current=False)`: update the
    /// field made_sequence_gap on the current, next and previous moves.
    ///
    /// Either:
    /// - we changed something related to the sequence on the current moves, so
    ///   we need to set the sequence as broken on the next moves before
    ///   updating (invalidate_current=True)
    /// - we are filling a gap, so we need to update the next move to remove
    ///   the flag (invalidate_current=False) (account_move.py:6524)
    pub(crate) async fn _update_sequence_made_gap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let invalidate_current: bool = p.get("invalidate_current", false)?;
        p.done()?;
        // moves_to_update = self.browse(self.ids) — the shared prefetch of the
        // Python `with_prefetch(all_ids)` has no equivalent in the port
        let moves_to_update = recs.browse(recs.ids().to_vec());
        if moves_to_update.is_empty() {
            return Ok(Ret::None);
        }

        // def browse(ids=()): use sudo() because the SQL query above has no
        // company filter and may return IDs from a parent/sibling company that
        // the current user cannot access. made_sequence_gap is a purely
        // technical housekeeping flag, so bypassing record rules here is safe.
        let browse = |ids: Vec<Id>| moves_to_update.sudo(true).browse(ids);

        // def _escape_like(value)
        let escape_like =
            |value: &str| value.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");

        recs.model("account.move")
            .flush_model(Some(&["name", "sequence_prefix", "sequence_number", "journal_id"]))
            .await?;
        let mut suffix_pairs: Vec<Value> = Vec::new();
        for move_ in moves_to_update.iter() {
            let suffix = into_value(move_.call("_get_sequence_suffix", &[], &Object::new()).await?).to_string();
            suffix_pairs.push(Value::Tuple(vec![
                Value::Int(db_id(&move_.id()?)?),
                Value::from(escape_like(&suffix)),
            ]));
        }
        // suffix_pairs=SQL(", ").join(suffix_pairs)
        let suffix_pairs_sql = SQL::new(", ")?.join(
            suffix_pairs.iter().map(|pair| SqlArg::Value(pair.clone())),
        )?;
        let move_ids = ids_param(&moves_to_update)?;
        // made_gap_data = self.env.execute_query(SQL(
        //     """SELECT ARRAY(...previous...), move.id, ARRAY(...next...)
        //        FROM account_move move
        //        JOIN (VALUES %(suffix_pairs)s) AS ms(move_id, suffix) ON ms.move_id = move.id
        //        WHERE move.id = ANY(%(move_ids)s)""",
        //     suffix_pairs=SQL(", ").join(suffix_pairs), move_ids=moves_to_update.ids))
        let sql = SQL::format(
            r#"
            SELECT ARRAY(
                            SELECT other.id
                              FROM account_move other
                             WHERE other.journal_id = move.journal_id
                               AND other.sequence_prefix = move.sequence_prefix
                               AND other.sequence_number < move.sequence_number
                               AND other.name LIKE '%%' || other.sequence_number || ms.suffix
                          ORDER BY other.sequence_number DESC
                             LIMIT 2
                   ),
                   move.id,
                   ARRAY(
                            SELECT other.id
                              FROM account_move other
                             WHERE other.journal_id = move.journal_id
                               AND other.sequence_prefix = move.sequence_prefix
                               AND other.sequence_number > move.sequence_number
                               AND other.name LIKE '%%' || other.sequence_number || ms.suffix
                          ORDER BY other.sequence_number ASC
                             LIMIT 2
                   )
              FROM account_move move
              JOIN (VALUES %s) AS ms(move_id, suffix) ON ms.move_id = move.id
             WHERE move.id = ANY(%s)
        "#,
            [SqlArg::Sql(suffix_pairs_sql), SqlArg::Value(move_ids)],
        )?;
        let made_gap_data = recs.env().execute_query(&sql).await?;
        // all_ids = tuple({id_ for row in made_gap_data for ids in row
        //                  for id_ in (ids if isinstance(ids, list) else [ids])})
        // (only the Python shape; the port has no shared prefetch to fill)
        let mut all_ids: HashSet<i64> = HashSet::new();
        for row in &made_gap_data {
            for ids in row {
                match ids {
                    Value::Array(items) => {
                        for id in items {
                            if let Some(id) = id.as_i64() {
                                all_ids.insert(id);
                            }
                        }
                    }
                    id => {
                        if let Some(id) = id.as_i64() {
                            all_ids.insert(id);
                        }
                    }
                }
            }
        }
        let _ = all_ids;
        for row in &made_gap_data {
            let previous_ids = row
                .first()
                .and_then(Value::as_slice)
                .map(|ids| ids.iter().filter_map(|id| id.as_i64().map(Id::Db)).collect::<Vec<_>>())
                .unwrap_or_default();
            let current_id = row.get(1).and_then(Value::as_i64).map(Id::Db);
            let next_ids = row
                .get(2)
                .and_then(Value::as_slice)
                .map(|ids| ids.iter().filter_map(|id| id.as_i64().map(Id::Db)).collect::<Vec<_>>())
                .unwrap_or_default();
            // move_p1, move_p2 = browse(previous_ids) if len(previous_ids) == 2
            //     else (browse(previous_ids), browse())
            // — Python unpacks the 2-record recordset into two singletons
            let (move_p1, move_p2) = if previous_ids.len() == 2 {
                (
                    browse(vec![previous_ids[0].clone()]),
                    browse(vec![previous_ids[1].clone()]),
                )
            } else {
                (browse(previous_ids.clone()), browse(Vec::new()))
            };
            // move_n1, move_n2 = browse(next_ids) if len(next_ids) == 2
            //     else (browse(next_ids), browse())
            let (move_n1, move_n2) = if next_ids.len() == 2 {
                (browse(vec![next_ids[0].clone()]), browse(vec![next_ids[1].clone()]))
            } else {
                (browse(next_ids.clone()), browse(Vec::new()))
            };
            let current_move = browse(current_id.map(|id| vec![id]).unwrap_or_default());

            // Since the value is stored, we prevent unnecessary writes to
            // made_sequence_gap by only assigning the value if it differs from
            // the checks
            let current_made_gap = ((!is_computed_with_mixin(recs, &current_move).await?
                || current_move.get("state").await?.as_str() != Some("posted"))
                && check_around(&move_p1, &current_move, &move_n1).await?) as bool;
            if current_move.get("made_sequence_gap").await?.is_truthy() != current_made_gap {
                current_move.set("made_sequence_gap", current_made_gap).await?;
            }

            if !move_n1.is_empty() {
                let n1_made_gap = ((invalidate_current && !move_p1.is_empty())
                    || check_around(
                        &if invalidate_current { browse(Vec::new()) } else { current_move.clone() },
                        &move_n1,
                        &move_n2,
                    )
                    .await?) as bool;
                if move_n1.get("made_sequence_gap").await?.is_truthy() != n1_made_gap {
                    move_n1.set("made_sequence_gap", n1_made_gap).await?;
                }
            }

            if !move_p1.is_empty()
                && (!is_computed_with_mixin(recs, &current_move).await?
                    || current_move.get("state").await?.as_str() != Some("posted")
                    || move_p1.get("state").await?.as_str() != Some("posted"))
            {
                let p1_made_gap = (check_around(
                    &move_p2,
                    &move_p1,
                    &if invalidate_current { browse(Vec::new()) } else { current_move.clone() },
                )
                .await?) as bool;
                if move_p1.get("made_sequence_gap").await?.is_truthy() != p1_made_gap {
                    move_p1.set("made_sequence_gap", p1_made_gap).await?;
                }
            }
        }

        recs.recs("journal_id")
            .await?
            .invalidate_recordset(Some(&["has_sequence_holes"]), true)
            .await?;
        Ok(Ret::None)
    }
}
